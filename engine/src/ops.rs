//! The moves a search can make, and the two passes built from them.
//!
//! [`Move`] names the four ways of editing a solution, with one way to price
//! one ([`State::price`]) and one way to commit it ([`State::apply`]).
//! [`greedy_pass`] and [`permute_pass`] are the construction and swap phases
//! of the Iterated Greedy; the other methods in [`crate::race`] build and
//! repair their solutions with the same two functions, so the methods differ
//! only in their search loops.

use crate::eval::State;
use crate::instance::Instance;
use crate::rng::Rng;

/// One edit of a solution. Positions index [`State::order`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Move {
    /// Schedule rejected job `job` at position `pos`.
    Insert { job: u32, pos: u32 },
    /// Reject the job at `pos`.
    Remove { pos: u32 },
    /// Move the job at `from` so that it ends up at index `to` of the
    /// resulting sequence (remove it, then insert it at `to`).
    Reposition { from: u32, to: u32 },
    /// Swap the job at `pos` for rejected job `job`.
    Swap { pos: u32, job: u32 },
}

impl State {
    /// Price one move: `None` when it is infeasible (a job would finish after
    /// its hard deadline), otherwise the total cost of the result, exact
    /// below `cutoff` and a lower bound at or above it. Pass `i64::MAX` for
    /// the exact price. See [`crate::eval`] for the cutoff contract.
    #[inline]
    pub fn price(&self, inst: &Instance, mv: Move, cutoff: i64) -> Option<i64> {
        match mv {
            Move::Insert { job, pos } => self.try_insert_within(inst, job, pos as usize, cutoff),
            Move::Remove { pos } => self.try_remove_within(inst, pos as usize, cutoff),
            Move::Reposition { from, to } => self.try_reposition_within(inst, from as usize, to as usize, cutoff),
            Move::Swap { pos, job } => self.try_replace_within(inst, job, pos as usize, cutoff),
        }
    }

    /// Commit a move. Feasibility is not checked here: price the move first.
    pub fn apply(&mut self, inst: &Instance, mv: Move) {
        match mv {
            Move::Insert { job, pos } => self.insert(inst, job, pos as usize),
            Move::Remove { pos } => self.remove(inst, pos as usize),
            Move::Reposition { from, to } => self.reposition(inst, from as usize, to as usize),
            Move::Swap { pos, job } => self.replace(inst, job, pos as usize),
        }
    }

    /// The job a move is about: the one entering the schedule for `Insert`
    /// and `Swap`, the one moved or removed otherwise. Tabu search forbids
    /// moves by this job.
    pub fn touched_job(&self, mv: Move) -> u32 {
        match mv {
            Move::Insert { job, .. } | Move::Swap { job, .. } => job,
            Move::Remove { pos } => self.order[pos as usize],
            Move::Reposition { from, .. } => self.order[from as usize],
        }
    }
}

/// Greedy construction: take the rejected jobs in a random order and schedule
/// each at its cheapest feasible position, when that beats leaving it
/// rejected.
///
/// `evals` advances by one per candidate position, pruned or not (see
/// [`State::best_insertion`]). `on_insert` is called after every insertion
/// with the new total cost, the evaluation count at that moment and the state,
/// which is what a caller recording an improvement trace needs.
pub fn greedy_pass(
    inst: &Instance,
    s: &mut State,
    rng: &mut Rng,
    evals: &mut u64,
    prune: bool,
    mut on_insert: impl FnMut(i64, u64, &State),
) {
    let mut pending = s.rejected();
    rng.shuffle(&mut pending);
    for jid in pending {
        if let Some((pos, cost)) = s.best_insertion(inst, jid, evals, prune) {
            s.insert(inst, jid, pos);
            on_insert(cost, *evals, s);
        }
    }
}

/// Swap phase: take the rejected jobs in a random order and exchange each
/// with the scheduled job whose replacement lowers the total cost the most,
/// if any does. One evaluation per scheduled position tried.
pub fn permute_pass(inst: &Instance, s: &mut State, rng: &mut Rng, evals: &mut u64, prune: bool) {
    let mut pending = s.rejected();
    rng.shuffle(&mut pending);
    for jid in pending {
        let mut best = None;
        // the cost to beat: no swap, then the best swap so far
        let mut cutoff = s.total();
        for pos in 0..s.order.len() {
            *evals += 1;
            let limit = if prune { cutoff } else { i64::MAX };
            if let Some(cost) = s.try_replace_within(inst, jid, pos, limit) {
                if cost < cutoff {
                    best = Some(pos);
                    cutoff = cost;
                }
            }
        }
        if let Some(pos) = best {
            s.replace(inst, jid, pos);
        }
    }
}

/// Whether cutoff pruning is exact on this instance: it is when no cost term
/// is negative, because only then is a partial cost a lower bound on the
/// total. Every shipped instance qualifies; a search must not prune on one
/// that does not.
pub fn prune_is_exact(inst: &Instance) -> bool {
    inst.setup_c.iter().all(|&c| c >= 0) && inst.jobs.iter().all(|j| j.mode_cost >= 0 && j.w >= 0 && j.rej >= 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{brute, revenue, tight, tiny};

    /// A random move over the current state, feasible or not.
    fn random_move(s: &State, rng: &mut Rng) -> Option<Move> {
        let rejected = s.rejected();
        let scheduled = s.order.len();
        match rng.below(4) {
            0 if !rejected.is_empty() => {
                Some(Move::Insert { job: rejected[rng.below(rejected.len())], pos: rng.below(scheduled + 1) as u32 })
            }
            1 if scheduled > 0 => Some(Move::Remove { pos: rng.below(scheduled) as u32 }),
            2 if scheduled > 1 => {
                Some(Move::Reposition { from: rng.below(scheduled) as u32, to: rng.below(scheduled) as u32 })
            }
            3 if scheduled > 0 && !rejected.is_empty() => {
                Some(Move::Swap { pos: rng.below(scheduled) as u32, job: rejected[rng.below(rejected.len())] })
            }
            _ => None,
        }
    }

    /// `apply` lands on exactly the state `price` predicted, and `price` says
    /// `None` exactly when the result would miss a deadline.
    #[test]
    fn apply_lands_where_price_said() {
        for inst in [tiny(), tight(), revenue()] {
            let mut rng = Rng::new(77);
            let mut s = State::all_rejected(&inst);
            let (mut applied, mut refused) = (0, 0);
            for _ in 0..4000 {
                let Some(mv) = random_move(&s, &mut rng) else { continue };
                let mut after = s.clone();
                after.apply(&inst, mv);
                let expect = brute(&inst, &after.order);
                assert_eq!(s.price(&inst, mv, i64::MAX), expect, "{mv:?} on {:?}", s.order);
                match expect {
                    Some(cost) => {
                        assert_eq!(after.total(), cost, "apply disagreed with price for {mv:?}");
                        s = after;
                        applied += 1;
                    }
                    None => refused += 1,
                }
            }
            assert!(applied > 500, "{}: only {applied} moves applied", inst.name);
            if inst.name == "tight" {
                assert!(refused > 200, "tight deadlines refused only {refused} moves");
            }
        }
    }

    #[test]
    fn touched_job_is_the_job_the_move_is_about() {
        let inst = tiny();
        let mut s = State::all_rejected(&inst);
        s.set_order(&inst, &[2, 0]);
        assert_eq!(s.touched_job(Move::Insert { job: 1, pos: 0 }), 1);
        assert_eq!(s.touched_job(Move::Swap { pos: 0, job: 1 }), 1);
        assert_eq!(s.touched_job(Move::Remove { pos: 0 }), 2);
        assert_eq!(s.touched_job(Move::Reposition { from: 1, to: 0 }), 0);
    }

    /// The two passes only ever lower the cost, count one evaluation per
    /// candidate, and behave identically with pruning on or off.
    #[test]
    fn the_passes_improve_and_pruning_changes_nothing() {
        for inst in [tiny(), tight()] {
            for seed in 0..50 {
                let run = |prune: bool| {
                    let mut rng = Rng::new(seed);
                    let mut s = State::all_rejected(&inst);
                    let mut evals = 0;
                    let mut costs = vec![s.total()];
                    greedy_pass(&inst, &mut s, &mut rng, &mut evals, prune, |cost, _, st| {
                        assert_eq!(cost, st.total());
                        costs.push(cost);
                    });
                    permute_pass(&inst, &mut s, &mut rng, &mut evals, prune);
                    costs.push(s.total());
                    assert!(costs.windows(2).all(|w| w[1] <= w[0]), "cost went up: {costs:?}");
                    assert_eq!(brute(&inst, &s.order), Some(s.total()));
                    (s.order, evals, costs)
                };
                assert_eq!(run(true), run(false), "{} seed {seed}", inst.name);
            }
        }
    }

    #[test]
    fn pruning_is_exact_only_without_negative_costs() {
        assert!(prune_is_exact(&tiny()));
        assert!(!prune_is_exact(&revenue()));
        for spoil in 0..4 {
            let mut inst = tiny();
            match spoil {
                0 => inst.jobs[1].w = -1,
                1 => inst.jobs[1].rej = -1,
                2 => inst.jobs[1].mode_cost = -1,
                _ => inst.setup_c[1] = -1,
            }
            assert!(!prune_is_exact(&inst), "negative term {spoil} went unnoticed");
        }
    }
}
