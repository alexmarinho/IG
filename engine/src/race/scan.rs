//! The neighbourhood Descent and Tabu search: which moves one scan looks at,
//! and in which order.
//!
//! The neighbours of a solution are every insertion of a rejected job, every
//! removal, every repositioning of a scheduled job and every swap of a
//! scheduled job for a rejected one. A scan returns the cheapest of them;
//! since ties go to the first candidate seen, the order below is part of the
//! search and must not change: insertions (by rejected job, then position),
//! removals, repositionings (by job, then target), swaps (by position, then
//! rejected job).
//!
//! On large instances that neighbourhood is too big to enumerate for every
//! step (a quarter of a million candidates at 500 jobs), so a scan samples it
//! instead: a fixed number of random candidates per kind of move. The draws
//! come from the racer's own PRNG, in the order written below, which is
//! equally part of the search.

use super::Ctx;
use crate::eval::State;
use crate::ops::Move;

/// Instances with more jobs than this are sampled rather than enumerated.
const SAMPLE_ABOVE: usize = 240;

/// Random candidates drawn per kind of move in a sampled scan.
const SAMPLES_PER_KIND: usize = 1_500;

/// The cheapest neighbour of `cur` that costs less than `ceiling` and that
/// `admit` accepts, with its cost; the first such candidate on a tie.
///
/// `rejected` must be the rejected set of `cur`, in ascending job index.
/// `admit(move, cost)` is asked only about candidates that would otherwise be
/// the new best, and is how Tabu applies its tabu list. Every candidate priced
/// is charged to `ctx`, admitted or not.
pub(super) fn best_neighbor(
    ctx: &mut Ctx,
    cur: &State,
    rejected: &[u32],
    ceiling: i64,
    admit: &mut dyn FnMut(Move, i64) -> bool,
) -> Option<(Move, i64)> {
    let scheduled = cur.order.len();
    let enumerate = ctx.inst().n() <= SAMPLE_ABOVE;
    let mut scan = Scan { ctx, cur, admit, best: None, cutoff: ceiling };
    if enumerate {
        for &job in rejected {
            for pos in 0..=scheduled {
                scan.consider(Move::Insert { job, pos: pos as u32 });
            }
        }
        for pos in 0..scheduled {
            scan.consider(Move::Remove { pos: pos as u32 });
        }
        for from in 0..scheduled {
            for to in 0..scheduled {
                if to != from {
                    scan.consider(Move::Reposition { from: from as u32, to: to as u32 });
                }
            }
        }
        for pos in 0..scheduled {
            for &job in rejected {
                scan.consider(Move::Swap { pos: pos as u32, job });
            }
        }
    } else {
        if !rejected.is_empty() {
            for _ in 0..SAMPLES_PER_KIND {
                let job = rejected[scan.ctx.rng().below(rejected.len())];
                let pos = scan.ctx.rng().below(scheduled + 1) as u32;
                scan.consider(Move::Insert { job, pos });
            }
        }
        if scheduled > 0 {
            for _ in 0..SAMPLES_PER_KIND {
                let pos = scan.ctx.rng().below(scheduled) as u32;
                scan.consider(Move::Remove { pos });
            }
            for _ in 0..SAMPLES_PER_KIND {
                let from = scan.ctx.rng().below(scheduled) as u32;
                let to = scan.ctx.rng().below(scheduled) as u32;
                // a draw that moves the job nowhere is neither priced nor charged
                if to != from {
                    scan.consider(Move::Reposition { from, to });
                }
            }
            if !rejected.is_empty() {
                for _ in 0..SAMPLES_PER_KIND {
                    let pos = scan.ctx.rng().below(scheduled) as u32;
                    let job = rejected[scan.ctx.rng().below(rejected.len())];
                    scan.consider(Move::Swap { pos, job });
                }
            }
        }
    }
    scan.best
}

struct Scan<'s, 'c> {
    ctx: &'s mut Ctx<'c>,
    cur: &'s State,
    admit: &'s mut dyn FnMut(Move, i64) -> bool,
    best: Option<(Move, i64)>,
    /// `ceiling` until a candidate is kept, then the cost of the best one
    cutoff: i64,
}

impl Scan<'_, '_> {
    /// Price one candidate and keep it if it is the new best. The running
    /// best is the pricer's cutoff: a candidate that cannot beat it does not
    /// need an exact price.
    ///
    /// Not inlined: there are eight call sites, and each copy would carry the
    /// whole four-way pricer into the WebAssembly the pages download.
    #[inline(never)]
    fn consider(&mut self, mv: Move) {
        if let Some(cost) = self.ctx.price(self.cur, mv, self.cutoff) {
            if cost < self.cutoff && (self.admit)(mv, cost) {
                self.best = Some((mv, cost));
                self.cutoff = cost;
            }
        }
    }
}
