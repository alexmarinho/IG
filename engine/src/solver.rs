//! The Iterated Greedy search loop.
//!
//! Build a solution with the greedy construction, then repeat: remove a few
//! scheduled jobs at random, let the construction put jobs back, optionally
//! run the swap pass, and keep the result if it is the best so far. The
//! evaluator, the two passes and the generator are shared with the other
//! methods and live in [`crate::eval`], [`crate::ops`] and [`crate::rng`].

use crate::instance::Instance;
use crate::ops::{greedy_pass, permute_pass, prune_is_exact};

pub use crate::eval::State;
pub use crate::rng::Rng;

/// Stagnant iterations per extra job destroyed, when the ramp is on.
const RAMP: u64 = 30;

/// Where each iteration starts from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Accept {
    /// The solution the previous iteration left, better or worse.
    Current,
    /// The best solution found so far.
    Best,
}

pub struct Params {
    /// Jobs removed per iteration.
    pub d: usize,
    /// Adaptive destruction: while the best stagnates, the destruction size
    /// grows from `d` towards `d_max`, one job every 30 stagnant iterations,
    /// and drops back to `d` on an improvement. `d_max <= d` turns it off.
    pub d_max: usize,
    pub accept: Accept,
    /// Run the swap pass after every construction.
    pub permute: bool,
    /// Wall-clock limit.
    pub seconds: f64,
    /// Stop as soon as the best cost is at or below this, in data units.
    pub target: Option<i64>,
    pub seed: u64,
}

pub struct Outcome {
    /// In deci-units (divide by 10 for data units).
    pub best_cost: i64,
    pub best_order: Vec<u32>,
    pub iterations: u64,
    pub evaluations: u64,
    pub elapsed: f64,
}

/// One Iterated Greedy run, advanced a number of iterations at a time. The
/// browser steps it between frames; [`solve`] steps it against a clock.
pub struct Run {
    /// The solution the search is working on.
    pub cur: State,
    /// The best solution found.
    pub best: State,
    rng: Rng,
    pub iterations: u64,
    /// Candidate positions priced so far (see `State::best_insertion`).
    pub evaluations: u64,
    pub d: usize,
    pub d_max: usize,
    /// iterations since the best last improved
    stall: u64,
    pub accept: Accept,
    pub permute: bool,
    prune: bool,
}

impl Run {
    /// Build the initial solution: the greedy construction on a shuffled job
    /// list, then the swap pass if `permute` is set.
    pub fn new(inst: &Instance, d: usize, accept: Accept, permute: bool, seed: u64) -> Run {
        Self::new_adaptive(inst, d, d, accept, permute, seed)
    }

    /// Like [`new`](Self::new), with the destruction size ramping up to
    /// `d_max` while the search stagnates.
    pub fn new_adaptive(inst: &Instance, d: usize, d_max: usize, accept: Accept, permute: bool, seed: u64) -> Run {
        Self::with_pruning(inst, d, d_max, accept, permute, seed, prune_is_exact(inst))
    }

    /// Like [`new_adaptive`](Self::new_adaptive), with cutoff pruning chosen
    /// by the caller. The run is the same with it on or off whenever
    /// `ops::prune_is_exact` holds for the instance; off is only slower.
    pub(crate) fn with_pruning(
        inst: &Instance,
        d: usize,
        d_max: usize,
        accept: Accept,
        permute: bool,
        seed: u64,
        prune: bool,
    ) -> Run {
        let mut rng = Rng::new(seed);
        let mut evaluations = 0;
        let mut cur = State::all_rejected(inst);
        greedy_pass(inst, &mut cur, &mut rng, &mut evaluations, prune, |_, _, _| {});
        if permute {
            permute_pass(inst, &mut cur, &mut rng, &mut evaluations, prune);
        }
        let best = cur.clone();
        Run { cur, best, rng, iterations: 0, evaluations, d, d_max: d_max.max(d), stall: 0, accept, permute, prune }
    }

    /// Jobs the next iteration will remove.
    pub fn destruction_size(&self) -> usize {
        (self.d + (self.stall / RAMP) as usize).min(self.d_max.max(self.d))
    }

    /// Run `iters` iterations. Returns whether the best improved.
    pub fn step(&mut self, inst: &Instance, iters: u64) -> bool {
        let before = self.best.total();
        for _ in 0..iters {
            self.iterations += 1;
            if let Accept::Best = self.accept {
                self.cur.clone_from(&self.best);
            }
            let d = self.destruction_size();
            self.cur.remove_random(inst, d, &mut self.rng);
            greedy_pass(inst, &mut self.cur, &mut self.rng, &mut self.evaluations, self.prune, |_, _, _| {});
            if self.permute {
                permute_pass(inst, &mut self.cur, &mut self.rng, &mut self.evaluations, self.prune);
            }
            if self.cur.total() < self.best.total() {
                self.best.clone_from(&self.cur);
                self.stall = 0;
            } else {
                self.stall += 1;
            }
        }
        self.best.total() < before
    }
}

/// Run until the time limit or the target cost, whichever comes first.
#[cfg(not(target_arch = "wasm32"))]
pub fn solve(inst: &Instance, params: &Params) -> Outcome {
    let start = std::time::Instant::now();
    let target = params.target.map(|t| t * 10);
    let mut run = Run::new_adaptive(inst, params.d, params.d_max, params.accept, params.permute, params.seed);

    while start.elapsed().as_secs_f64() < params.seconds {
        if target.is_some_and(|t| run.best.total() <= t) {
            break;
        }
        run.step(inst, 1);
    }

    Outcome {
        best_cost: run.best.total(),
        best_order: run.best.order.clone(),
        iterations: run.iterations,
        evaluations: run.evaluations,
        elapsed: start.elapsed().as_secs_f64(),
    }
}
