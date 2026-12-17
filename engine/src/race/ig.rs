//! The Iterated Greedy racer: [`crate::solver::Run`] itself, behind the race's
//! budget and readouts.
//!
//! The other five methods are written for the race. This one is the engine the
//! benchmark was measured with and the CLI runs, and the point of racing it is
//! that the line on the page is that engine and not a second implementation.
//! So this file adds no search. It steps a `Run` one destroy-and-rebuild
//! iteration at a time, and does three things around it:
//!
//! * seeds it like every other racer, from the race seed and the method name;
//! * settles the budget: `Run` counts its own evaluations, so after every
//!   iteration the difference is charged through `Ctx::charge_engine`;
//! * reports: improvements, the cost of the solution being worked on, the
//!   iteration number, and the destruction size as `phase_arg`.
//!
//! The run is built on the first slice rather than at construction, because
//! building it is the greedy construction and that spends budget.

use super::{status, Common, Ctx, IgConfig, Method};
use crate::eval::State;
use crate::rng::method_seed;
use crate::solver::Run;

pub struct IgState {
    cfg: IgConfig,
    seed: u64,
    /// `None` until the first slice builds it
    run: Option<Run>,
    /// `run.evaluations` as of the last charge
    settled: u64,
}

impl IgState {
    pub fn new(race_seed: u32, cfg: IgConfig, common: &mut Common) -> IgState {
        common.status_key = status::CONSTRUCTING_GREEDY;
        common.phase_arg = cfg.d as u32;
        IgState { cfg, seed: method_seed(race_seed, Method::Ig), run: None, settled: 0 }
    }

    /// The solution the engine is working on (`Run::cur`), or the empty
    /// schedule before the first slice.
    pub fn incumbent<'s>(&'s self, common: &'s Common) -> &'s State {
        match &self.run {
            Some(run) => &run.cur,
            None => &common.best,
        }
    }

    pub fn advance(&mut self, ctx: &mut Ctx) {
        let Some(run) = self.run.as_mut() else {
            // The construction (and the swap phase, if on) is one indivisible
            // step and ends the slice.
            let IgConfig { d, accept, permute } = self.cfg;
            let run = Run::with_pruning(ctx.inst(), d, d, accept, permute, self.seed, ctx.prune());
            self.report(ctx, &run);
            self.run = Some(run);
            return;
        };
        while ctx.has_credit() {
            run.step(ctx.inst(), 1);
            let evaluations = run.evaluations - self.settled;
            self.settled = run.evaluations;
            ctx.charge_engine(evaluations);
            ctx.note(run.best.total(), &run.best);
            ctx.set_cur_cost(run.cur.total());
            ctx.status(status::IG_LOOP, run.iterations as u32);
        }
    }

    /// Charge and report a freshly built run.
    fn report(&mut self, ctx: &mut Ctx, run: &Run) {
        ctx.charge_engine(run.evaluations - self.settled);
        self.settled = run.evaluations;
        ctx.note(run.best.total(), &run.best);
        ctx.set_cur_cost(run.cur.total());
        ctx.status(status::IG_LOOP, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instance::Instance;
    use crate::race::{Body, Racer};
    use crate::solver::Accept;
    use crate::testing::{instance, THREE_FAMILIES};

    const IG: IgConfig = IgConfig { d: 3, accept: Accept::Current, permute: true };

    /// Nine jobs, three families, one binding deadline.
    fn fixture() -> Instance {
        instance(
            "ig-fixture",
            3,
            2,
            &THREE_FAMILIES,
            10,
            &[
                (0, 10, 0, 15, 2, 50, 1000),
                (1, 8, 5, 30, 3, 60, 1000),
                (0, 6, 0, 12, 1, 40, 1000),
                (2, 7, 2, 20, 4, 55, 90),
                (1, 4, 0, 9, 5, 70, 1000),
                (2, 9, 12, 26, 1, 35, 1000),
                (0, 5, 18, 40, 2, 45, 1000),
                (1, 11, 3, 33, 2, 65, 1000),
                (2, 3, 7, 17, 6, 80, 1000),
            ],
        )
    }

    fn run_to(inst: &Instance, seed: u32, budget: u64, slice: i64) -> Racer {
        let mut r = Racer::new(inst, Method::Ig, seed, budget, IG);
        while !r.common.done {
            r.advance(inst, slice);
        }
        r
    }

    fn engine(r: &Racer) -> &Run {
        match &r.body {
            Body::Ig(s) => s.run.as_ref().expect("the run is built"),
            _ => panic!("not the IG racer"),
        }
    }

    /// The racer must be the engine, not a copy of it: a bare `Run` on the
    /// same seed, stepped the same number of iterations, lands on the same
    /// cost, sequence and evaluation count.
    #[test]
    fn the_racer_is_exactly_solver_run() {
        let inst = fixture();
        let r = run_to(&inst, 7, 40_000, 4096);
        let iterations = engine(&r).iterations;

        let mut bare = Run::new(&inst, IG.d, IG.accept, IG.permute, method_seed(7, Method::Ig));
        bare.step(&inst, iterations);

        assert_eq!(r.common.best_cost, bare.best.total(), "best cost");
        assert_eq!(r.common.best.order, bare.best.order, "best sequence");
        assert_eq!(r.common.evals, bare.evaluations, "evaluations");
        assert_eq!(r.incumbent().order, bare.cur.order, "current solution");
        assert_eq!(r.common.phase_arg as usize, IG.d);
    }

    /// Every evaluation the engine counted reached the race's budget, once.
    #[test]
    fn the_budget_matches_the_engines_own_counter() {
        let inst = fixture();
        let r = run_to(&inst, 11, 25_000, 512);
        assert_eq!(r.common.evals, engine(&r).evaluations);
    }

    #[test]
    fn slice_size_is_invariant() {
        let inst = fixture();
        let reference = run_to(&inst, 3, 20_000, 1_000_000_000);
        for slice in [1i64, 137, 5_000] {
            let r = run_to(&inst, 3, 20_000, slice);
            assert_eq!(r.common.evals, reference.common.evals, "slice {slice}");
            assert_eq!(r.common.trace, reference.common.trace, "slice {slice}");
            assert_eq!(r.common.best_cost, reference.common.best_cost, "slice {slice}");
            assert_eq!(r.common.best.order, reference.common.best.order, "slice {slice}");
            assert_eq!(engine(&r).iterations, engine(&reference).iterations, "slice {slice}");
        }
    }

    /// The racer passes its pruning flag on to the engine, and the run is the
    /// same either way.
    #[test]
    fn pruning_changes_only_wall_clock() {
        let inst = fixture();
        let pruned = run_to(&inst, 9, 20_000, 512);
        let mut plain = Racer::new(&inst, Method::Ig, 9, 20_000, IG);
        plain.common.prune = false;
        while !plain.common.done {
            plain.advance(&inst, 512);
        }
        assert_eq!(pruned.common.evals, plain.common.evals);
        assert_eq!(pruned.common.trace, plain.common.trace);
        assert_eq!(pruned.common.best.order, plain.common.best.order);
        assert_eq!(pruned.incumbent().order, plain.incumbent().order);
    }

    #[test]
    fn the_trace_is_monotone_and_ends_at_the_best() {
        let inst = fixture();
        let r = run_to(&inst, 5, 30_000, 1024);
        assert!(!r.common.trace.is_empty());
        for w in r.common.trace.windows(2) {
            assert!(w[1].1 < w[0].1, "trace must strictly decrease");
            assert!(w[1].0 >= w[0].0, "trace must advance in evaluations");
        }
        assert_eq!(r.common.trace.last().expect("non-empty").1, r.common.best_cost);
        assert!(r.common.evals >= 30_000, "the overshoot must be reported");
    }

    #[test]
    fn the_race_seed_reaches_the_engine() {
        let inst = fixture();
        let a = run_to(&inst, 1, 15_000, 2048);
        let b = run_to(&inst, 2, 15_000, 2048);
        assert_ne!(a.common.trace, b.common.trace);
    }
}
