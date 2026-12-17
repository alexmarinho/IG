//! Local descent: steepest improvement over the shared neighbourhood, until
//! nothing in it is cheaper. The baseline for what a plain hill-climb buys.
//!
//! One greedy construction, then repeated scans (see [`super::scan`]): each
//! takes the single cheapest neighbour, and only if it beats the current
//! solution. It is steepest descent, not first-improvement, and it stops at
//! the first local optimum with the status `STUCK_LOCAL`.

use super::scan::best_neighbor;
use super::{status, Common, Ctx};
use crate::eval::State;
use crate::instance::Instance;

pub struct DescentState {
    cur: State,
    /// the rejected set of `cur`, refreshed after every move
    rejected: Vec<u32>,
    building: bool,
}

impl DescentState {
    pub fn new(inst: &Instance, common: &mut Common) -> DescentState {
        let cur = State::all_rejected(inst);
        common.cur_cost = cur.total();
        common.status_key = status::CONSTRUCTING_GREEDY;
        DescentState { cur, rejected: Vec::with_capacity(inst.n()), building: true }
    }

    pub fn incumbent(&self) -> &State {
        &self.cur
    }

    pub fn advance(&mut self, ctx: &mut Ctx) {
        if self.building {
            // The construction is one indivisible step and ends the slice.
            ctx.greedy_pass(&mut self.cur, true);
            self.cur.rejected_into(&mut self.rejected);
            ctx.set_cur_cost(self.cur.total());
            ctx.status(status::DESCENDING, 0);
            self.building = false;
            return;
        }

        while ctx.has_credit() {
            // Only a neighbour cheaper than the current solution is of
            // interest, which makes the current cost the scan's ceiling.
            match best_neighbor(ctx, &self.cur, &self.rejected, ctx.cur_cost(), &mut |_, _| true) {
                Some((mv, cost)) => {
                    self.cur.apply(ctx.inst(), mv);
                    // The scan's winner priced below the cutoff, so its price
                    // was exact and the move must land on it.
                    debug_assert_eq!(self.cur.total(), cost, "apply disagreed with price for {mv:?}");
                    self.cur.rejected_into(&mut self.rejected);
                    ctx.note(cost, &self.cur);
                    ctx.set_cur_cost(cost);
                }
                None => {
                    ctx.finish(status::STUCK_LOCAL, 0);
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::race::{IgConfig, Method, Racer};
    use crate::solver::Accept;
    use crate::testing::{brute, instance, THREE_FAMILIES};

    /// Nine jobs, three setup families, one binding hard deadline, and
    /// rejection costs low enough that some jobs stay out. The pinned run
    /// below depends on every number here.
    fn fixture() -> Instance {
        instance(
            "descent-fixture",
            3,
            2,
            &THREE_FAMILIES,
            10,
            &[
                (0, 10, 0, 15, 2, 50, 1000),
                (1, 8, 5, 30, 3, 60, 1000),
                (0, 6, 0, 12, 1, 40, 1000),
                (2, 7, 3, 25, 4, 70, 95),
                (1, 5, 12, 20, 2, 30, 1000),
                (2, 9, 0, 40, 1, 55, 1000),
                (0, 4, 20, 45, 3, 45, 1000),
                (1, 12, 0, 55, 1, 80, 1000),
                (2, 3, 8, 18, 5, 25, 1000),
            ],
        )
    }

    fn racer(inst: &Instance, seed: u32) -> Racer {
        Racer::new(inst, Method::Descent, seed, u64::MAX, IgConfig { d: 4, accept: Accept::Current, permute: true })
    }

    fn run(inst: &Instance, seed: u32, slice: i64) -> Racer {
        let mut r = racer(inst, seed);
        let mut guard = 0;
        while !r.common.done {
            r.advance(inst, slice);
            guard += 1;
            assert!(guard < 1_000_000, "descent did not terminate");
        }
        r
    }

    /// A fixed instance, a fixed seed, an exact expected run.
    #[test]
    fn descent_is_pinned_on_the_fixture() {
        let inst = fixture();
        let r = run(&inst, 1, i64::MAX / 4);

        assert_eq!(r.common.best_cost, 197, "best cost (deci-units)");
        assert_eq!(r.common.evals, 432, "evaluations spent");
        assert_eq!(r.incumbent().order, vec![5, 8, 3, 1, 6, 7], "final sequence");
        assert_eq!(r.common.status_key, status::STUCK_LOCAL);
        // The first seven points are the construction, one per improving
        // insertion; the rest are descent steps, a full scan apart.
        assert_eq!(
            r.common.trace,
            vec![
                (1, 440),
                (3, 380),
                (6, 363),
                (10, 352),
                (15, 327),
                (27, 296),
                (41, 243),
                (120, 229),
                (199, 206),
                (278, 201),
                (357, 197),
            ],
            "improvement trace (evals, deci-cost)"
        );

        assert_eq!(brute(&inst, &r.incumbent().order), Some(197));
        assert_eq!(r.common.best.order, r.incumbent().order);
        assert_eq!(r.common.best_cost, r.common.cur_cost);
    }

    #[test]
    fn slice_size_does_not_change_the_result() {
        let inst = fixture();
        for seed in [1u32, 7, 12345, 0xDEAD_BEEF] {
            let a = run(&inst, seed, i64::MAX / 4);
            for slice in [1i64, 3, 137, 5000] {
                let b = run(&inst, seed, slice);
                assert_eq!(a.common.best_cost, b.common.best_cost, "seed {seed} slice {slice}");
                assert_eq!(a.common.evals, b.common.evals, "seed {seed} slice {slice}");
                assert_eq!(a.common.trace, b.common.trace, "seed {seed} slice {slice}");
                assert_eq!(a.incumbent().order, b.incumbent().order, "seed {seed} slice {slice}");
            }
        }
    }

    #[test]
    fn pruning_changes_only_wall_clock() {
        let inst = fixture();
        for seed in [1u32, 7, 12345] {
            let pruned = run(&inst, seed, 500);
            let mut plain = racer(&inst, seed);
            plain.common.prune = false;
            while !plain.common.done {
                plain.advance(&inst, 500);
            }
            assert_eq!(pruned.common.evals, plain.common.evals, "seed {seed}");
            assert_eq!(pruned.common.trace, plain.common.trace, "seed {seed}");
            assert_eq!(pruned.common.best_cost, plain.common.best_cost, "seed {seed}");
            assert_eq!(pruned.incumbent().order, plain.incumbent().order, "seed {seed}");
        }
    }

    /// The trace only goes down, and the run stops where no neighbour is
    /// cheaper, which is checked against every neighbour priced from scratch.
    #[test]
    fn it_stops_at_a_true_local_optimum() {
        let inst = fixture();
        for seed in [1u32, 2, 3, 4, 5] {
            let r = run(&inst, seed, 999);
            for w in r.common.trace.windows(2) {
                assert!(w[1].1 < w[0].1, "trace not monotone: {:?}", r.common.trace);
                assert!(w[1].0 >= w[0].0, "trace evals went backwards");
            }
            let order = r.incumbent().order.clone();
            let cost = brute(&inst, &order).expect("final sequence is feasible");
            assert_eq!(cost, r.common.best_cost);

            let rejected: Vec<u32> = (0..inst.n() as u32).filter(|j| !order.contains(j)).collect();
            let mut neighbours: Vec<Vec<u32>> = Vec::new();
            for &j in &rejected {
                for p in 0..=order.len() {
                    let mut o = order.clone();
                    o.insert(p, j);
                    neighbours.push(o);
                }
            }
            for i in 0..order.len() {
                let mut o = order.clone();
                o.remove(i);
                neighbours.push(o);
                for p in 0..order.len() {
                    let mut o = order.clone();
                    let j = o.remove(i);
                    o.insert(p, j);
                    neighbours.push(o);
                }
                for &j in &rejected {
                    let mut o = order.clone();
                    o[i] = j;
                    neighbours.push(o);
                }
            }
            for neighbour in neighbours {
                if let Some(c) = brute(&inst, &neighbour) {
                    assert!(c >= cost, "seed {seed}: not a local optimum, {neighbour:?} costs {c} < {cost}");
                }
            }
        }
    }

    #[test]
    fn seeds_produce_different_runs() {
        let inst = fixture();
        let traces: Vec<_> = (0..8u32).map(|s| run(&inst, s, 777).common.trace).collect();
        assert!(traces.windows(2).any(|w| w[0] != w[1]), "every seed produced the identical trace");
    }

    #[test]
    fn a_finished_racer_spends_nothing() {
        let inst = fixture();
        let mut r = run(&inst, 1, i64::MAX / 4);
        let spent = r.common.evals;
        assert_eq!(r.advance(&inst, 10_000), 0);
        assert_eq!(r.common.evals, spent);
    }
}
