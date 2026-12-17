//! Greedy construction: the simplest racer, and the only one that finishes on
//! its own. It shows where a construction lands with no improvement after it:
//! one pass over the jobs in a random order, each placed at its cheapest
//! feasible position, or left rejected when no position beats that.
//!
//! This is the same construction every other method starts from
//! ([`crate::ops::greedy_pass`]), run one job at a time so that the page can
//! watch it: credit is checked between jobs, and one job's scan of
//! `order.len() + 1` positions is the indivisible step.

use super::{status, Common, Ctx};
use crate::eval::State;
use crate::instance::Instance;
use crate::ops::Move;

pub struct GreedyState {
    cur: State,
    /// the jobs in the order they will be tried, once shuffled
    pending: Vec<u32>,
    /// how many of `pending` have been tried
    next: usize,
    shuffled: bool,
}

impl GreedyState {
    pub fn new(inst: &Instance, common: &mut Common) -> GreedyState {
        let cur = State::all_rejected(inst);
        common.status_key = status::CONSTRUCTING;
        GreedyState { cur, pending: Vec::new(), next: 0, shuffled: false }
    }

    pub fn incumbent(&self) -> &State {
        &self.cur
    }

    pub fn advance(&mut self, ctx: &mut Ctx) {
        if !self.shuffled {
            self.cur.rejected_into(&mut self.pending);
            ctx.rng().shuffle(&mut self.pending);
            self.shuffled = true;
        }

        while self.next < self.pending.len() && ctx.has_credit() {
            let job = self.pending[self.next];
            self.next += 1;
            if let Some((pos, cost)) = ctx.best_insertion(&self.cur, job) {
                self.cur.apply(ctx.inst(), Move::Insert { job, pos: pos as u32 });
                ctx.note(cost, &self.cur);
                ctx.set_cur_cost(cost);
            }
        }

        if self.next == self.pending.len() {
            ctx.finish(status::DONE_CONSTRUCTIVE, 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::instance::Instance;
    use crate::race::{status, IgConfig, Method, Racer};
    use crate::solver::Accept;
    use crate::testing::{brute, instance, tiny};

    const IG: IgConfig = IgConfig { d: 4, accept: Accept::Current, permute: true };

    fn racer(inst: &Instance, budget: u64) -> Racer {
        Racer::new(inst, Method::Greedy, 1234, budget, IG)
    }

    /// Ten jobs in two setup families, with deadlines tight enough and
    /// rejection costs mixed enough that some jobs are left out and the
    /// insertion positions differ. The pinned run below depends on every
    /// number here.
    fn ten() -> Instance {
        instance(
            "ten",
            2,
            0,
            &[(0, 1, 4, 30), (1, 0, 3, 20)],
            25,
            &[
                (0, 9, 0, 20, 20, 300, 120),
                (1, 7, 3, 25, 5, 120, 120),
                (0, 12, 0, 40, 10, 260, 120),
                (1, 5, 10, 30, 30, 90, 120),
                (0, 8, 6, 35, 15, 150, 120),
                (1, 11, 0, 50, 8, 400, 120),
                (0, 6, 15, 45, 25, 70, 120),
                (1, 9, 20, 60, 12, 210, 120),
                (0, 4, 2, 18, 40, 330, 120),
                (1, 10, 8, 55, 6, 180, 120),
            ],
        )
    }

    fn run_to_end(inst: &Instance, slice: i64) -> Racer {
        let mut r = racer(inst, u64::MAX);
        while !r.common.done {
            r.advance(inst, slice);
        }
        r
    }

    /// A fixed instance, a fixed seed, an exact expected run.
    #[test]
    fn greedy_golden_run_on_ten() {
        let inst = ten();
        let r = run_to_end(&inst, 1_000_000_000);

        // one scan per job, of order.len() + 1 positions, in insertion order
        assert_eq!(r.common.evals, 51);
        assert_eq!(r.common.status_key, status::DONE_CONSTRUCTIVE);
        assert!(r.common.done);

        assert_eq!(r.incumbent().order, vec![0, 8, 4, 3, 1, 7, 5, 9]);
        assert_eq!(r.common.best_cost, 748);
        assert_eq!(r.common.best.order, r.incumbent().order);
        assert_eq!(
            r.common.trace,
            vec![(1, 1765), (3, 1490), (6, 1365), (10, 1180), (15, 1115), (27, 1084), (34, 831), (42, 748)]
        );

        assert_eq!(Some(r.common.best_cost), brute(&inst, &r.common.best.order));
        assert_eq!(r.incumbent().total(), r.common.best_cost);
    }

    #[test]
    fn slice_size_is_invariant() {
        let inst = ten();
        let reference = run_to_end(&inst, 1_000_000_000);
        for slice in [1i64, 7, 137, 5_000] {
            let r = run_to_end(&inst, slice);
            assert_eq!(r.common.evals, reference.common.evals, "slice {slice}");
            assert_eq!(r.common.trace, reference.common.trace, "slice {slice}");
            assert_eq!(r.incumbent().order, reference.incumbent().order, "slice {slice}");
            assert_eq!(r.common.best_cost, reference.common.best_cost, "slice {slice}");
        }
    }

    #[test]
    fn pruning_does_not_change_the_run() {
        let inst = ten();
        let pruned = run_to_end(&inst, 1_000_000_000);
        let mut plain = racer(&inst, u64::MAX);
        plain.common.prune = false;
        while !plain.common.done {
            plain.advance(&inst, 137);
        }
        assert_eq!(plain.common.evals, pruned.common.evals);
        assert_eq!(plain.common.trace, pruned.common.trace);
        assert_eq!(plain.incumbent().order, pruned.incumbent().order);
        assert_eq!(plain.common.best_cost, pruned.common.best_cost);
    }

    /// A construction normally stops because it ran out of jobs; one that runs
    /// out of budget first says so, and reports what it actually spent.
    #[test]
    fn budget_exhaustion_is_reported_not_hidden() {
        let inst = ten();
        let mut r = racer(&inst, 5);
        let spent = r.advance(&inst, 1);
        assert!(spent >= 1, "an insertion scan is indivisible");
        while !r.common.done {
            r.advance(&inst, 1);
        }
        assert_eq!(r.common.status_key, status::BUDGET_EXHAUSTED);
        assert!(r.common.evals >= 5, "the overshoot must be reported");
    }

    /// It commits only strict improvements, so the trace strictly decreases.
    #[test]
    fn greedy_only_commits_improvements() {
        let inst = tiny();
        let r = run_to_end(&inst, 3);
        for w in r.common.trace.windows(2) {
            assert!(w[1].1 < w[0].1, "trace must be strictly decreasing");
        }
        assert_eq!(Some(r.incumbent().total()), brute(&inst, &r.incumbent().order));
        assert!(r.common.evals > 0);
    }
}
