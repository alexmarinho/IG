//! The method race: six search strategies on one instance, sharing one
//! objective, one PRNG and one budget.
//!
//! The six are a greedy construction, a local descent, tabu search with and
//! without diversification, a memetic algorithm and the Iterated Greedy. The
//! page runs them side by side to show what each idea buys, and that is only a
//! fair picture if nothing but the search loop differs between them:
//!
//! * **One objective.** Every method holds its solutions in [`State`] and
//!   prices through it, so all six costs are on the published scale.
//! * **One budget.** The currency is *evaluations*: one candidate priced is one
//!   unit, however much of the sequence the pricer walked. All spending goes
//!   through [`Ctx`], and a test enforces that nothing else touches the
//!   counter. A method may overshoot its budget only by the one indivisible
//!   step it was in (a construction pass, a neighbourhood scan, a generation).
//! * **One PRNG.** Each method draws from its own SplitMix64 stream, seeded
//!   from the race seed and the method's name (see [`crate::rng`]).
//!
//! A race is deterministic: the same seed and budget replay the same six runs
//! on every machine. The caller advances one method at a time by a *slice* of
//! evaluations; unspent or overspent credit carries to the method's next
//! slice, so the slice size changes how often the caller gets control back and
//! never the result.
//!
//! The methods are a closed set dispatched by `match`: nothing outside this
//! module can add one, and the per-frame snapshot reads [`Common`] without
//! dispatching at all.

pub mod ama;
pub mod ctx;
pub mod descent;
pub mod greedy;
pub mod ig;
mod scan;
pub mod tabu;

pub use ctx::Ctx;

use ama::AmaState;
use descent::DescentState;
use greedy::GreedyState;
use ig::IgState;
use tabu::TabuState;

use crate::eval::State;
use crate::instance::Instance;
use crate::rng::{method_seed, Rng};
use crate::solver::Accept;

/// What a racer is doing, as a number the page maps to a translated label.
///
/// The numbering is a wire format shared with every page that reads the
/// snapshot: append, never reorder or reuse.
pub mod status {
    pub const PREPARING: u32 = 0;
    pub const CONSTRUCTING: u32 = 1;
    pub const CONSTRUCTING_GREEDY: u32 = 2;
    /// Reserved: no method emits it, and the pages still carry its label.
    pub const CONSTRUCTING_EDD: u32 = 3;
    pub const DESCENDING: u32 = 4;
    pub const STUCK_LOCAL: u32 = 5;
    pub const DONE_CONSTRUCTIVE: u32 = 6;
    pub const ITERATION: u32 = 7;
    pub const GENERATION: u32 = 8;
    pub const DIVERSIFIED: u32 = 9;
    pub const BREEDING: u32 = 10;
    pub const IG_LOOP: u32 = 11;
    pub const BUDGET_EXHAUSTED: u32 = 12;
}

/// "No solution yet", kept out of band so that the search never handles a
/// float; the snapshot turns it into `f64::INFINITY`.
pub const NO_COST: i64 = i64::MAX;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Method {
    Greedy = 0,
    Descent = 1,
    Tabu = 2,
    TabuDiv = 3,
    Ama = 4,
    Ig = 5,
}

/// Number of methods in a race.
pub const N_METHODS: usize = 6;

/// The methods, in the order the snapshot and the pages index them.
pub const METHODS: [Method; N_METHODS] =
    [Method::Greedy, Method::Descent, Method::Tabu, Method::TabuDiv, Method::Ama, Method::Ig];

impl Method {
    /// The method's name on the pages. Its PRNG stream is seeded from this
    /// string, so renaming a method also changes its run.
    pub fn id(self) -> &'static str {
        match self {
            Method::Greedy => "greedy",
            Method::Descent => "descent",
            Method::Tabu => "tabu",
            Method::TabuDiv => "tabudiv",
            Method::Ama => "ama",
            Method::Ig => "ig",
        }
    }
}

/// The Iterated Greedy's own controls, passed through a race so that its IG
/// racer is configured the way the page's controls say.
#[derive(Clone, Copy)]
pub struct IgConfig {
    pub d: usize,
    pub accept: Accept,
    pub permute: bool,
}

/// What the race tracks for every racer, whatever its method.
pub struct Common {
    pub method: Method,
    /// Evaluations spent so far.
    pub evals: u64,
    /// Evaluations the racer may spend; it stops once `evals` reaches it.
    pub budget: u64,
    /// Slice credit not yet spent (negative after an overshoot), carried to
    /// the next slice.
    pub credit: i64,
    /// The best solution found, and its cost (`NO_COST` until there is one).
    pub best: State,
    pub best_cost: i64,
    /// Cost of the solution the method is currently working on.
    pub cur_cost: i64,
    /// Every improvement of the best: `(evaluations spent, cost)`.
    pub trace: Vec<(u64, i64)>,
    /// One of [`status`], and a number that goes with it (an iteration or
    /// generation count).
    pub status_key: u32,
    pub status_arg: u32,
    /// A method parameter the page shows: destruction size (IG), tabu tenure,
    /// population size (AMA).
    pub phase_arg: u32,
    /// The racer has finished, by exhausting its budget or its method.
    pub done: bool,
    /// The best / the current solution changed since the last snapshot.
    pub best_changed: bool,
    pub cur_changed: bool,
    pub rng: Rng,
    /// Whether cutoff pruning is on. It is on whenever it is exact, and a run
    /// is identical with it off (only slower), which is what the tests that
    /// clear this flag check.
    pub prune: bool,
}

impl Common {
    fn new(inst: &Instance, method: Method, race_seed: u32, budget: u64) -> Common {
        let best = State::all_rejected(inst);
        Common {
            method,
            evals: 0,
            budget,
            credit: 0,
            best,
            best_cost: NO_COST,
            cur_cost: NO_COST,
            trace: Vec::new(),
            status_key: status::PREPARING,
            status_arg: 0,
            phase_arg: 0,
            done: false,
            best_changed: true,
            cur_changed: true,
            rng: Rng::new(method_seed(race_seed, method)),
            prune: crate::ops::prune_is_exact(inst),
        }
    }
}

pub(crate) enum Body {
    Greedy(GreedyState),
    Descent(DescentState),
    /// Both tabu variants; diversification is a flag on the same search.
    Tabu(TabuState),
    Ama(AmaState),
    Ig(IgState),
}

/// One method running on one instance.
pub struct Racer {
    pub common: Common,
    pub(crate) body: Body,
}

impl Racer {
    pub fn new(inst: &Instance, method: Method, race_seed: u32, budget: u64, ig: IgConfig) -> Racer {
        let mut common = Common::new(inst, method, race_seed, budget);
        let body = match method {
            Method::Greedy => Body::Greedy(GreedyState::new(inst, &mut common)),
            Method::Descent => Body::Descent(DescentState::new(inst, &mut common)),
            Method::Tabu | Method::TabuDiv => Body::Tabu(TabuState::new(inst, method == Method::TabuDiv, &mut common)),
            Method::Ama => Body::Ama(AmaState::new(inst, &mut common)),
            Method::Ig => Body::Ig(IgState::new(race_seed, ig, &mut common)),
        };
        Racer { common, body }
    }

    /// Advance by about `slice` evaluations and return how many were spent,
    /// which can be more (the last step is never cut short) or fewer (the
    /// racer finished, or was still paying back an earlier overshoot).
    pub fn advance(&mut self, inst: &Instance, slice: i64) -> u64 {
        if self.common.done {
            return 0;
        }
        if self.common.evals >= self.common.budget {
            self.common.done = true;
            self.common.status_key = status::BUDGET_EXHAUSTED;
            self.common.status_arg = 0;
            return 0;
        }
        let Racer { common, body } = self;
        let mut ctx = Ctx::open(inst, common, slice);
        match body {
            Body::Greedy(s) => s.advance(&mut ctx),
            Body::Descent(s) => s.advance(&mut ctx),
            Body::Tabu(s) => s.advance(&mut ctx),
            Body::Ama(s) => s.advance(&mut ctx),
            Body::Ig(s) => s.advance(&mut ctx),
        }
        ctx.close()
    }

    /// The solution the method is working on right now, which the page draws
    /// as the racer's live schedule. Not necessarily its best.
    pub fn incumbent(&self) -> &State {
        match &self.body {
            Body::Greedy(s) => s.incumbent(),
            Body::Descent(s) => s.incumbent(),
            Body::Tabu(s) => s.incumbent(),
            Body::Ama(s) => s.incumbent(&self.common),
            Body::Ig(s) => s.incumbent(&self.common),
        }
    }
}

/// One racer's scalars, in the fixed 64-byte layout the pages read straight
/// out of WebAssembly memory once per frame. The byte offsets in the comments
/// are part of that contract.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct RacerSnapshot {
    /// Best cost in data units (deci / 10); `f64::INFINITY` until there is one.
    pub best_cost: f64, // 0
    /// Cost of the solution being worked on, data units.
    pub cur_cost: f64, // 8
    /// Evaluations spent; an `f64` so JavaScript reads it exactly past 2^32.
    pub evals: f64, // 16
    pub status_key: u32, // 24
    pub status_arg: u32, // 28
    /// bit 0: done · bit 1: best changed · bit 2: current solution changed
    pub flags: u32, // 32
    /// Points in the improvement trace so far (the page pulls the new ones).
    pub trace_len: u32, // 36
    /// Jobs scheduled in the current solution, and in the best.
    pub order_len: u32, // 40
    pub best_len: u32,   // 44
    pub phase_arg: u32,  // 48
    pub _pad: [u32; 3],  // 52..64
}

impl RacerSnapshot {
    pub const EMPTY: RacerSnapshot = RacerSnapshot {
        best_cost: f64::INFINITY,
        cur_cost: f64::INFINITY,
        evals: 0.0,
        status_key: status::PREPARING,
        status_arg: 0,
        flags: 0,
        trace_len: 0,
        order_len: 0,
        best_len: 0,
        phase_arg: 0,
        _pad: [0; 3],
    };
}

const _: () = assert!(std::mem::size_of::<RacerSnapshot>() == 64);

#[inline]
fn data_units(cost: i64) -> f64 {
    if cost == NO_COST {
        f64::INFINITY
    } else {
        cost as f64 / 10.0
    }
}

/// All six methods on one instance.
pub struct Race {
    pub racers: Vec<Racer>,
    /// Jobs in the instance: the stride of the two order blocks below.
    pub n: usize,
    /// Each racer's current sequence, `N_METHODS * n` job indices; racer `m`
    /// owns `orders[m * n..]`, filled to its `order_len`.
    pub orders: Vec<u32>,
    /// Each racer's best sequence, laid out like `orders`.
    pub best: Vec<u32>,
}

impl Race {
    pub fn new(inst: &Instance, seed: u32, budget: u64, ig: IgConfig) -> Race {
        let n = inst.n();
        Race {
            racers: METHODS.iter().map(|&m| Racer::new(inst, m, seed, budget, ig)).collect(),
            n,
            orders: vec![0; N_METHODS * n],
            best: vec![0; N_METHODS * n],
        }
    }

    /// Advance method `m` (an index into [`METHODS`]); see [`Racer::advance`].
    pub fn step(&mut self, inst: &Instance, m: u32, slice: i64) -> u64 {
        match self.racers.get_mut(m as usize) {
            Some(r) => r.advance(inst, slice),
            None => 0,
        }
    }

    /// The improvement trace of method `m`.
    pub fn trace(&self, m: u32) -> &[(u64, i64)] {
        match self.racers.get(m as usize) {
            Some(r) => &r.common.trace,
            None => &[],
        }
    }

    /// Write every racer's scalars to `out`, and copy the current sequences
    /// (`flags` bit 0) and the best sequences (bit 1) into the order blocks.
    /// Clears the changed flags.
    pub fn snapshot(&mut self, out: &mut [RacerSnapshot; N_METHODS], flags: u32) {
        let n = self.n;
        for (i, r) in self.racers.iter_mut().enumerate() {
            let incumbent = r.incumbent();
            let c = &r.common;
            out[i] = RacerSnapshot {
                best_cost: data_units(c.best_cost),
                cur_cost: data_units(c.cur_cost),
                evals: c.evals as f64,
                status_key: c.status_key,
                status_arg: c.status_arg,
                flags: (c.done as u32) | ((c.best_changed as u32) << 1) | ((c.cur_changed as u32) << 2),
                trace_len: c.trace.len() as u32,
                order_len: incumbent.order.len() as u32,
                best_len: c.best.order.len() as u32,
                phase_arg: c.phase_arg,
                _pad: [0; 3],
            };
            if flags & 1 != 0 {
                self.orders[i * n..i * n + incumbent.order.len()].copy_from_slice(&incumbent.order);
            }
            if flags & 2 != 0 {
                self.best[i * n..i * n + c.best.order.len()].copy_from_slice(&c.best.order);
            }
            r.common.best_changed = false;
            r.common.cur_changed = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pages read the snapshot by byte offset.
    #[test]
    fn the_snapshot_layout_is_the_documented_one() {
        use std::mem::offset_of;
        assert_eq!(std::mem::size_of::<RacerSnapshot>(), 64);
        assert_eq!(offset_of!(RacerSnapshot, best_cost), 0);
        assert_eq!(offset_of!(RacerSnapshot, cur_cost), 8);
        assert_eq!(offset_of!(RacerSnapshot, evals), 16);
        assert_eq!(offset_of!(RacerSnapshot, status_key), 24);
        assert_eq!(offset_of!(RacerSnapshot, status_arg), 28);
        assert_eq!(offset_of!(RacerSnapshot, flags), 32);
        assert_eq!(offset_of!(RacerSnapshot, trace_len), 36);
        assert_eq!(offset_of!(RacerSnapshot, order_len), 40);
        assert_eq!(offset_of!(RacerSnapshot, best_len), 44);
        assert_eq!(offset_of!(RacerSnapshot, phase_arg), 48);
    }

    /// The status numbers and the method order are a wire format.
    #[test]
    fn the_wire_numbering_is_stable() {
        let statuses = [
            status::PREPARING,
            status::CONSTRUCTING,
            status::CONSTRUCTING_GREEDY,
            status::CONSTRUCTING_EDD,
            status::DESCENDING,
            status::STUCK_LOCAL,
            status::DONE_CONSTRUCTIVE,
            status::ITERATION,
            status::GENERATION,
            status::DIVERSIFIED,
            status::BREEDING,
            status::IG_LOOP,
            status::BUDGET_EXHAUSTED,
        ];
        for (expected, &key) in statuses.iter().enumerate() {
            assert_eq!(key as usize, expected);
        }
        let ids: Vec<&str> = METHODS.iter().map(|m| m.id()).collect();
        assert_eq!(ids, ["greedy", "descent", "tabu", "tabudiv", "ama", "ig"]);
        for (index, &m) in METHODS.iter().enumerate() {
            assert_eq!(m as usize, index);
        }
    }
}
