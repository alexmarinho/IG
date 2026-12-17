//! The objective, and the incremental evaluator that prices it.
//!
//! [`State`] is one solution *and* its evaluator: the sequence of scheduled
//! jobs, the rejected set, and the caches that make a candidate edit cheap to
//! price. Every search method in this crate holds its solutions in this type
//! and prices through it, and so does the CLI when it validates against
//! `benchmark.json`, so a cost printed anywhere is on the published scale by
//! construction.
//!
//! **The objective** (the 2015 thesis; Thevenin et al. 2015). Scheduled jobs
//! run in sequence order, each as early as possible. A scheduled job costs its
//! setup cost from the previous family, its mode cost and its weighted
//! tardiness; a rejected job costs its rejection cost. A sequence is
//! infeasible when any job would finish after its hard deadline. All money is
//! in deci-units (see [`crate::instance`]).
//!
//! **Why pricing is cheap.** The state caches, for the current sequence, each
//! position's finish time and the cumulative cost up to it. An edit changes
//! nothing before the edited position, so a pricer starts from the cached
//! prefix, re-times only the jobs after the edit, and stops at the first job
//! whose finish time comes out unchanged: an idle gap absorbed the shift, so
//! everything after it keeps its cached cost as well. That is `O(k)` in the
//! jobs actually disturbed rather than `O(n)`, the optimisation the 2015
//! thesis left as future work.
//!
//! **Cutoffs.** Each pricer takes a `cutoff` and may stop early once the cost
//! accumulated so far reaches it, returning that partial cost. When no cost
//! term is negative the partial cost is a lower bound on the candidate's
//! total, so a candidate that has already reached the incumbent can be dropped
//! without finishing its walk. A returned cost below `cutoff` is always exact.
//! Pass `i64::MAX` for an exact price; that is also the only correct choice on
//! an instance with a negative cost term (see [`crate::ops::prune_is_exact`]).

use crate::instance::{Instance, Job};
use crate::rng::Rng;

/// When `job` finishes if it runs next on a machine that is free at `t` in
/// setup state `state`. The setup may overlap the wait for the release date,
/// so processing starts at `max(t + setup, release)`.
#[inline(always)]
fn finish_time(inst: &Instance, t: i64, state: usize, job: &Job) -> i64 {
    let setup = inst.setup_t(state, job.fam);
    t.max(job.rel - setup) + setup + job.p
}

/// What a scheduled job costs when it follows `state` and finishes at `finish`.
#[inline(always)]
fn job_cost(inst: &Instance, state: usize, job: &Job, finish: i64) -> i64 {
    inst.setup_c(state, job.fam) + job.mode_cost + (finish - job.due).max(0) * job.w
}

/// The machine partway through a candidate sequence.
struct Walk {
    /// when the machine is next free
    t: i64,
    /// the setup state it is in (the family of the last job run)
    state: usize,
    /// what the jobs run so far cost
    cost: i64,
}

impl Walk {
    /// Run `job` next whatever its deadline; returns its finish time.
    #[inline(always)]
    fn run(&mut self, inst: &Instance, job: &Job) -> i64 {
        let finish = finish_time(inst, self.t, self.state, job);
        self.cost += job_cost(inst, self.state, job, finish);
        self.t = finish;
        self.state = job.fam;
        finish
    }

    /// Run `job` next if it meets its hard deadline; `None` leaves the walk
    /// where it was.
    #[inline(always)]
    fn place(&mut self, inst: &Instance, job: &Job) -> Option<i64> {
        if finish_time(inst, self.t, self.state, job) > job.end_max {
            return None;
        }
        Some(self.run(inst, job))
    }
}

/// Evaluated state of one solution: sequence + rejected set + cached times/costs.
pub struct State {
    /// The scheduled jobs (indices into `Instance::jobs`), in run order.
    pub order: Vec<u32>,
    /// `in_seq[j]` is true when job `j` is scheduled; the rest are rejected.
    pub in_seq: Vec<bool>,
    /// finish time per position
    fin: Vec<i64>,
    /// cumulative cost of the scheduled jobs up to each position, inclusive
    cum: Vec<i64>,
    /// Cost of the scheduled jobs.
    pub perf_cost: i64,
    /// Cost of the rejected jobs.
    pub rej_cost: i64,
}

// A manual `Clone` so that `clone_from` reuses the destination's buffers: the
// derived one is `*self = other.clone()`, which allocates four vectors on
// every accepted move.
impl Clone for State {
    fn clone(&self) -> Self {
        State {
            order: self.order.clone(),
            in_seq: self.in_seq.clone(),
            fin: self.fin.clone(),
            cum: self.cum.clone(),
            perf_cost: self.perf_cost,
            rej_cost: self.rej_cost,
        }
    }

    fn clone_from(&mut self, other: &Self) {
        self.order.clone_from(&other.order);
        self.in_seq.clone_from(&other.in_seq);
        self.fin.clone_from(&other.fin);
        self.cum.clone_from(&other.cum);
        self.perf_cost = other.perf_cost;
        self.rej_cost = other.rej_cost;
    }
}

impl State {
    /// The empty schedule: every job rejected.
    pub fn all_rejected(inst: &Instance) -> State {
        State {
            order: Vec::new(),
            in_seq: vec![false; inst.n()],
            fin: Vec::new(),
            cum: Vec::new(),
            perf_cost: 0,
            rej_cost: inst.jobs.iter().map(|j| j.rej).sum(),
        }
    }

    /// Total cost of the solution, in deci-units.
    #[inline(always)]
    pub fn total(&self) -> i64 {
        self.perf_cost + self.rej_cost
    }

    /// The rejected jobs, in ascending job index.
    pub fn rejected(&self) -> Vec<u32> {
        let mut out = Vec::new();
        self.rejected_into(&mut out);
        out
    }

    /// [`rejected`](Self::rejected) into a caller-owned buffer, for a search
    /// that refreshes the set after every move and should not allocate.
    ///
    /// The ascending order is part of the search: the construction pass
    /// shuffles this list, so a different starting order is a different run.
    pub fn rejected_into(&self, out: &mut Vec<u32>) {
        out.clear();
        out.extend((0..self.in_seq.len() as u32).filter(|&j| !self.in_seq[j as usize]));
    }

    /// Recompute the caches from `self.order`, in `O(n)`. Deadlines are not
    /// checked here; feasibility is the pricers' job, before a move is made.
    pub fn rebuild(&mut self, inst: &Instance) {
        self.fin.clear();
        self.cum.clear();
        let mut walk = Walk { t: 0, state: inst.init_state, cost: 0 };
        for &jid in &self.order {
            let finish = walk.run(inst, &inst.jobs[jid as usize]);
            self.fin.push(finish);
            self.cum.push(walk.cost);
        }
        self.perf_cost = walk.cost;
    }

    /// Replace the whole sequence: `order` becomes the schedule and every
    /// other job is rejected, as are the jobs of `order` that would miss their
    /// hard deadline (see [`rebuild_feasible`](Self::rebuild_feasible)).
    pub fn set_order(&mut self, inst: &Instance, order: &[u32]) {
        self.order.clear();
        self.order.extend_from_slice(order);
        self.in_seq.fill(false);
        for &jid in order {
            self.in_seq[jid as usize] = true;
        }
        self.rej_cost =
            inst.jobs.iter().zip(&self.in_seq).filter(|(_, &scheduled)| !scheduled).map(|(job, _)| job.rej).sum();
        self.rebuild_feasible(inst);
    }

    /// Recompute the caches like [`rebuild`](Self::rebuild), rejecting every
    /// job that would finish after its hard deadline, so that what is left is
    /// feasible.
    ///
    /// The edits that change a sequence wholesale rather than by one priced
    /// move go through here. A crossover child is an arbitrary order, and
    /// removing jobs can delay the ones after them when a direct setup takes
    /// longer than the detour through the removed job's family.
    fn rebuild_feasible(&mut self, inst: &Instance) {
        let State { order, in_seq, fin, cum, perf_cost, rej_cost } = self;
        fin.clear();
        cum.clear();
        let mut walk = Walk { t: 0, state: inst.init_state, cost: 0 };
        order.retain(|&jid| {
            let job = &inst.jobs[jid as usize];
            match walk.place(inst, job) {
                Some(finish) => {
                    fin.push(finish);
                    cum.push(walk.cost);
                    true
                }
                None => {
                    in_seq[jid as usize] = false;
                    *rej_cost += job.rej;
                    false
                }
            }
        });
        *perf_cost = walk.cost;
    }

    /// The machine just before position `pos`, and the cached cost of the
    /// jobs before it.
    #[inline(always)]
    fn before(&self, inst: &Instance, pos: usize) -> (Walk, i64) {
        if pos == 0 {
            (Walk { t: 0, state: inst.init_state, cost: 0 }, 0)
        } else {
            let last = &inst.jobs[self.order[pos - 1] as usize];
            (Walk { t: self.fin[pos - 1], state: last.fam, cost: 0 }, self.cum[pos - 1])
        }
    }

    /// Finish pricing a candidate: re-time the cached sequence from position
    /// `from` on, continuing `walk` (the machine after the edit), and return
    /// the candidate's total. `base` is everything the edit leaves alone or
    /// fixes up front: the cached prefix and the rejection costs.
    ///
    /// Stops at the cutoff (see the module documentation), or as soon as a job
    /// finishes when it used to: from there on the cached costs still hold.
    #[inline(always)]
    fn finish_walk(&self, inst: &Instance, mut walk: Walk, from: usize, base: i64, cutoff: i64) -> Option<i64> {
        // Saturating: with a negative cost term `base` can be negative, and
        // `i64::MAX - base` would overflow exactly when no cutoff was asked for.
        let budget = cutoff.saturating_sub(base);
        for i in from..self.order.len() {
            let finish = walk.place(inst, &inst.jobs[self.order[i] as usize])?;
            if walk.cost >= budget {
                return Some(base + walk.cost);
            }
            if finish == self.fin[i] {
                return Some(base + walk.cost + (self.perf_cost - self.cum[i]));
            }
        }
        Some(base + walk.cost)
    }

    /// Total cost after inserting rejected job `jid` at position `pos`, or
    /// `None` if that is infeasible.
    pub fn try_insert(&self, inst: &Instance, jid: u32, pos: usize) -> Option<i64> {
        self.try_insert_within(inst, jid, pos, i64::MAX)
    }

    /// [`try_insert`](Self::try_insert) with a cutoff: exact below `cutoff`, a
    /// lower bound at or above it (see the module documentation).
    pub fn try_insert_within(&self, inst: &Instance, jid: u32, pos: usize, cutoff: i64) -> Option<i64> {
        let job = &inst.jobs[jid as usize];
        let (mut walk, prefix) = self.before(inst, pos);
        walk.place(inst, job)?;
        self.finish_walk(inst, walk, pos, prefix + self.rej_cost - job.rej, cutoff)
    }

    /// Total cost after swapping the job at `pos` for rejected job `jid`, or
    /// `None` if that is infeasible.
    pub fn try_replace(&self, inst: &Instance, jid: u32, pos: usize) -> Option<i64> {
        self.try_replace_within(inst, jid, pos, i64::MAX)
    }

    /// [`try_replace`](Self::try_replace) with a cutoff, as in
    /// [`try_insert_within`](Self::try_insert_within).
    pub fn try_replace_within(&self, inst: &Instance, jid: u32, pos: usize, cutoff: i64) -> Option<i64> {
        let out = &inst.jobs[self.order[pos] as usize];
        let job = &inst.jobs[jid as usize];
        let (mut walk, prefix) = self.before(inst, pos);
        walk.place(inst, job)?;
        self.finish_walk(inst, walk, pos + 1, prefix + self.rej_cost - job.rej + out.rej, cutoff)
    }

    /// Total cost after rejecting the job at `pos`, or `None` if that is
    /// infeasible, with a cutoff as in
    /// [`try_insert_within`](Self::try_insert_within).
    ///
    /// Removing a job can make the sequence infeasible: its neighbours now
    /// meet across a different setup, which can be longer than the two it
    /// replaces.
    pub fn try_remove_within(&self, inst: &Instance, pos: usize, cutoff: i64) -> Option<i64> {
        let out = &inst.jobs[self.order[pos] as usize];
        let (walk, prefix) = self.before(inst, pos);
        self.finish_walk(inst, walk, pos + 1, prefix + self.rej_cost + out.rej, cutoff)
    }

    /// Total cost after moving the job at `from` so that it ends up at index
    /// `to` of the resulting sequence, or `None` if that is infeasible, with a
    /// cutoff as in [`try_insert_within`](Self::try_insert_within).
    pub fn try_reposition_within(&self, inst: &Instance, from: usize, to: usize, cutoff: i64) -> Option<i64> {
        if from == to {
            return Some(self.total());
        }
        let (lo, hi) = (from.min(to), from.max(to));
        let (mut walk, prefix) = self.before(inst, lo);
        let base = prefix + self.rej_cost;
        let budget = cutoff.saturating_sub(base);
        // Between the two positions every job has shifted by one, so nothing
        // lines up with the caches until the walk is past both.
        for i in lo..=hi {
            let jid = if i == to {
                self.order[from]
            } else if from < to {
                self.order[i + 1]
            } else {
                self.order[i - 1]
            };
            walk.place(inst, &inst.jobs[jid as usize])?;
            if walk.cost >= budget {
                return Some(base + walk.cost);
            }
        }
        self.finish_walk(inst, walk, hi + 1, base, cutoff)
    }

    /// Schedule rejected job `jid` at position `pos`.
    pub fn insert(&mut self, inst: &Instance, jid: u32, pos: usize) {
        self.order.insert(pos, jid);
        self.in_seq[jid as usize] = true;
        self.rej_cost -= inst.jobs[jid as usize].rej;
        self.rebuild(inst);
    }

    /// Swap the job at `pos` for rejected job `jid`.
    pub fn replace(&mut self, inst: &Instance, jid: u32, pos: usize) {
        let out = std::mem::replace(&mut self.order[pos], jid);
        self.in_seq[out as usize] = false;
        self.in_seq[jid as usize] = true;
        self.rej_cost += inst.jobs[out as usize].rej - inst.jobs[jid as usize].rej;
        self.rebuild(inst);
    }

    /// Reject the job at `pos`.
    pub fn remove(&mut self, inst: &Instance, pos: usize) {
        let out = self.order.remove(pos);
        self.in_seq[out as usize] = false;
        self.rej_cost += inst.jobs[out as usize].rej;
        self.rebuild(inst);
    }

    /// Move the job at `from` so that it ends up at index `to`.
    pub fn reposition(&mut self, inst: &Instance, from: usize, to: usize) {
        let jid = self.order.remove(from);
        self.order.insert(to, jid);
        self.rebuild(inst);
    }

    /// Reject every scheduled job for which `keep` is false, preserving the
    /// order of the rest. A job left late by the removals is rejected too.
    pub fn retain(&mut self, inst: &Instance, mut keep: impl FnMut(u32) -> bool) {
        let State { order, in_seq, rej_cost, .. } = self;
        order.retain(|&jid| {
            let kept = keep(jid);
            if !kept {
                in_seq[jid as usize] = false;
                *rej_cost += inst.jobs[jid as usize].rej;
            }
            kept
        });
        self.rebuild_feasible(inst);
    }

    /// Reject `d` scheduled jobs chosen uniformly at random (all of them if
    /// fewer are scheduled): the Iterated Greedy's destruction. A job left
    /// late by the removals is rejected too.
    pub fn remove_random(&mut self, inst: &Instance, d: usize, rng: &mut Rng) {
        for _ in 0..d.min(self.order.len()) {
            let out = self.order.remove(rng.below(self.order.len()));
            self.in_seq[out as usize] = false;
            self.rej_cost += inst.jobs[out as usize].rej;
        }
        self.rebuild_feasible(inst);
    }

    /// The cheapest feasible position at which to schedule rejected job `jid`,
    /// with its total cost, or `None` when no position beats leaving the job
    /// rejected. Ties go to the earliest position.
    ///
    /// `evals` is advanced by one per position, always `order.len() + 1` in
    /// all. With `prune` the scan drops candidates that provably cannot win
    /// (the cutoff inside the pricer, and an outer stop once the cached prefix
    /// alone costs as much as the best so far), and still counts them, so the
    /// evaluation count never depends on whether pruning is on.
    pub fn best_insertion(&self, inst: &Instance, jid: u32, evals: &mut u64, prune: bool) -> Option<(usize, i64)> {
        let positions = self.order.len() + 1;
        let mut best = None;
        // the cost to beat: staying rejected, then the best position so far
        let mut cutoff = self.total();
        for pos in 0..positions {
            if prune && pos > 0 && self.cum[pos - 1] >= cutoff {
                *evals += (positions - pos) as u64;
                break;
            }
            *evals += 1;
            let limit = if prune { cutoff } else { i64::MAX };
            if let Some(cost) = self.try_insert_within(inst, jid, pos, limit) {
                if cost < cutoff {
                    best = Some((pos, cost));
                    cutoff = cost;
                }
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{assert_within_contract, brute, instance, random_edit, revenue, tight, tiny};

    /// Every pricer, at every position, must agree with an evaluation from
    /// scratch, over a random walk of states.
    fn pricers_match_brute_force(inst: &Instance, seed: u64, steps: usize) {
        let mut rng = Rng::new(seed);
        let mut s = State::all_rejected(inst);
        for _ in 0..steps {
            random_edit(inst, &mut s, &mut rng);
            assert_eq!(Some(s.total()), brute(inst, &s.order), "cached total of {:?}", s.order);
            let n = s.order.len();
            for jid in s.rejected() {
                for pos in 0..=n {
                    let mut o = s.order.clone();
                    o.insert(pos, jid);
                    assert_eq!(s.try_insert(inst, jid, pos), brute(inst, &o), "insert {jid} at {pos} of {:?}", s.order);
                }
                for pos in 0..n {
                    let mut o = s.order.clone();
                    o[pos] = jid;
                    assert_eq!(
                        s.try_replace(inst, jid, pos),
                        brute(inst, &o),
                        "replace {pos} by {jid} in {:?}",
                        s.order
                    );
                }
            }
            for pos in 0..n {
                let mut o = s.order.clone();
                o.remove(pos);
                assert_eq!(s.try_remove_within(inst, pos, i64::MAX), brute(inst, &o), "remove {pos} of {:?}", s.order);
            }
            for from in 0..n {
                for to in 0..n {
                    let mut o = s.order.clone();
                    let j = o.remove(from);
                    o.insert(to, j);
                    assert_eq!(
                        s.try_reposition_within(inst, from, to, i64::MAX),
                        brute(inst, &o),
                        "reposition {from}->{to} of {:?}",
                        s.order
                    );
                }
            }
        }
    }

    #[test]
    fn incremental_matches_bruteforce() {
        pricers_match_brute_force(&tiny(), 42, 2000);
    }

    /// The same check where it used to fail: with a negative cost term the
    /// cached prefix can be negative, and the unbounded cutoff overflowed
    /// against it, cutting the walk short and returning a partial cost.
    #[test]
    fn incremental_matches_bruteforce_with_negative_costs() {
        let inst = revenue();
        assert!(!crate::ops::prune_is_exact(&inst));
        pricers_match_brute_force(&inst, 42, 2000);
    }

    /// The cutoff contract, for all four pricers: `i64::MAX` is the exact
    /// price, and under any cutoff a candidate that costs less than it is
    /// priced exactly while every other outcome is `None` or a lower bound at
    /// or above the cutoff, never a spuriously cheap winner.
    #[test]
    fn within_cutoff_is_exact_and_safe() {
        let inst = tiny();
        let mut rng = Rng::new(123);
        let mut s = State::all_rejected(&inst);
        for _ in 0..4000 {
            random_edit(&inst, &mut s, &mut rng);
            let total = s.total();
            let n = s.order.len();
            for cutoff in [0, total / 2, total, total + 1] {
                for jid in s.rejected() {
                    for pos in 0..=n {
                        assert_within_contract(
                            s.try_insert(&inst, jid, pos),
                            s.try_insert_within(&inst, jid, pos, cutoff),
                            cutoff,
                        );
                    }
                    for pos in 0..n {
                        assert_within_contract(
                            s.try_replace(&inst, jid, pos),
                            s.try_replace_within(&inst, jid, pos, cutoff),
                            cutoff,
                        );
                    }
                }
                for pos in 0..n {
                    let exact = s.try_remove_within(&inst, pos, i64::MAX);
                    assert_within_contract(exact, s.try_remove_within(&inst, pos, cutoff), cutoff);
                    for to in 0..n {
                        let exact = s.try_reposition_within(&inst, pos, to, i64::MAX);
                        assert_within_contract(exact, s.try_reposition_within(&inst, pos, to, cutoff), cutoff);
                    }
                }
            }
        }
    }

    /// Pruning may only save time: the chosen position, its cost and the
    /// evaluation count are the same with it on or off.
    #[test]
    fn best_insertion_is_the_same_with_and_without_pruning() {
        let inst = tiny();
        let mut rng = Rng::new(7);
        let mut s = State::all_rejected(&inst);
        for _ in 0..2000 {
            random_edit(&inst, &mut s, &mut rng);
            for jid in s.rejected() {
                let (mut pruned_evals, mut plain_evals) = (0, 0);
                let pruned = s.best_insertion(&inst, jid, &mut pruned_evals, true);
                let plain = s.best_insertion(&inst, jid, &mut plain_evals, false);
                assert_eq!(pruned, plain, "job {jid} into {:?}", s.order);
                assert_eq!(pruned_evals, plain_evals);
                assert_eq!(plain_evals, s.order.len() as u64 + 1);
                // and it is the cheapest feasible position, earliest on ties
                let mut expect: Option<(usize, i64)> = None;
                for pos in 0..=s.order.len() {
                    if let Some(c) = s.try_insert(&inst, jid, pos) {
                        if c < expect.map_or(s.total(), |(_, best)| best) {
                            expect = Some((pos, c));
                        }
                    }
                }
                assert_eq!(plain, expect);
            }
        }
    }

    /// Every way of changing a solution leaves the caches describing it.
    #[test]
    fn edits_keep_the_state_consistent() {
        let inst = tiny();
        let mut rng = Rng::new(5);
        let mut s = State::all_rejected(&inst);
        let consistent = |s: &State| {
            let mut fresh = State::all_rejected(&inst);
            fresh.set_order(&inst, &s.order);
            assert_eq!((s.total(), &s.in_seq, s.rej_cost), (fresh.total(), &fresh.in_seq, fresh.rej_cost));
            assert_eq!(s.rejected().len() + s.order.len(), inst.n());
        };
        for step in 0..1000 {
            random_edit(&inst, &mut s, &mut rng);
            consistent(&s);
            if !s.order.is_empty() {
                let pos = rng.below(s.order.len());
                match step % 3 {
                    0 => s.remove(&inst, pos),
                    1 => s.reposition(&inst, pos, rng.below(s.order.len())),
                    _ => s.retain(&inst, |jid| jid % 2 == 0),
                }
                consistent(&s);
            }
        }
    }

    #[test]
    fn set_order_matches_incremental_construction() {
        let inst = tiny();
        let mut seated = State::all_rejected(&inst);
        seated.set_order(&inst, &[2, 0]);
        let mut built = State::all_rejected(&inst);
        built.insert(&inst, 2, 0);
        built.insert(&inst, 0, 1);
        assert_eq!((&seated.order, &seated.in_seq), (&built.order, &built.in_seq));
        assert_eq!((seated.perf_cost, seated.rej_cost), (built.perf_cost, built.rej_cost));
        assert_eq!(seated.rejected(), [1]);
    }

    /// A whole order is cut down to its feasible part: walking it from the
    /// front, every job that would finish late is rejected and the walk goes
    /// on without it.
    #[test]
    fn set_order_rejects_the_jobs_that_would_be_late() {
        let inst = tight();
        let mut rng = Rng::new(5);
        let mut order: Vec<u32> = (0..inst.n() as u32).collect();
        let mut dropped_some = false;
        for _ in 0..200 {
            rng.shuffle(&mut order);
            let mut s = State::all_rejected(&inst);
            s.set_order(&inst, &order);
            assert_eq!(brute(&inst, &s.order), Some(s.total()), "{order:?} left {:?}", s.order);
            // what is left is the input with some jobs taken out, in order
            let mut rest = order.iter().filter(|j| s.in_seq[**j as usize]);
            assert!(s.order.iter().all(|j| rest.next() == Some(j)));
            dropped_some |= s.order.len() < order.len();
        }
        assert!(dropped_some, "the fixture's deadlines never bound");
    }

    /// Removing a job can make a later one late when going straight from the
    /// family before it to the family after it takes longer than the detour.
    /// The bulk removals reject such a job rather than keep a late schedule.
    #[test]
    fn removals_never_leave_a_late_job() {
        // From family 0, family 2 is 40 away directly but 2 via family 1.
        let inst = instance(
            "detour",
            3,
            0,
            &[(0, 1, 1, 0), (1, 2, 1, 0), (0, 2, 40, 0)],
            0,
            &[(0, 3, 0, 99, 0, 10, 100), (1, 2, 0, 99, 0, 10, 100), (2, 4, 0, 99, 0, 10, 12)],
        );
        let mut s = State::all_rejected(&inst);
        s.set_order(&inst, &[0, 1, 2]);
        assert_eq!(s.order, [0, 1, 2], "on time through the detour");

        let mut retained = s.clone();
        retained.retain(&inst, |job| job != 1);
        assert_eq!(retained.order, [0], "job 2 would finish at 47 > 12");
        assert_eq!(brute(&inst, &retained.order), Some(retained.total()));

        // remove_random: whichever job goes, what is left is feasible
        for seed in 0..20 {
            let mut destroyed = s.clone();
            destroyed.remove_random(&inst, 1, &mut Rng::new(seed));
            assert_eq!(brute(&inst, &destroyed.order), Some(destroyed.total()));
        }
    }
}
