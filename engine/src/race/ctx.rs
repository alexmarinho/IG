//! `Ctx`: a racer's budget for one slice, and the only code that spends it.
//!
//! A method never touches the evaluation counter. It asks a `Ctx` to price a
//! move, to scan for an insertion or to run a construction pass, and the `Ctx`
//! charges for it. The test at the bottom of this file keeps it that way by
//! checking that no other file in `race/` writes to an evaluation counter.
//!
//! What costs what:
//!
//! * one candidate priced is one evaluation, however far the pricer walked;
//! * a candidate that pruning skipped is charged as if it had been priced, so
//!   a run spends the same with pruning on or off;
//! * a solution produced whole rather than by a priced move (a destruction, a
//!   crossover child) costs one evaluation, the full pricing it stands for.

use crate::eval::State;
use crate::instance::Instance;
use crate::ops::Move;
use crate::race::Common;
use crate::rng::Rng;

/// A slice of budget, opened around one `advance` call.
pub struct Ctx<'a> {
    inst: &'a Instance,
    common: &'a mut Common,
    /// evaluations this slice may still spend; goes negative on an overshoot
    credit: i64,
    /// the racer's evaluation count when the slice opened
    start: u64,
}

impl<'a> Ctx<'a> {
    pub(super) fn open(inst: &'a Instance, common: &'a mut Common, slice: i64) -> Ctx<'a> {
        let credit = common.credit.saturating_add(slice);
        let start = common.evals;
        Ctx { inst, common, credit, start }
    }

    /// Close the slice: carry the remaining credit (or the debt) to the next
    /// one, and return the evaluations spent in this one.
    pub(super) fn close(self) -> u64 {
        self.common.credit = self.credit;
        self.common.evals - self.start
    }

    #[inline]
    fn charge(&mut self, evaluations: u64) {
        self.common.evals += evaluations;
        self.credit -= evaluations as i64;
    }

    /// Whether the method may start another step: the slice has credit left
    /// and the racer is neither finished nor out of budget. A step, once
    /// started, runs to its end.
    #[inline]
    pub fn has_credit(&self) -> bool {
        self.credit > 0 && !self.common.done && self.common.evals < self.common.budget
    }

    /// Price one move for one evaluation. The cutoff is only applied when
    /// pruning is exact on this instance; otherwise the price is exact.
    #[inline]
    pub fn price(&mut self, s: &State, mv: Move, cutoff: i64) -> Option<i64> {
        self.charge(1);
        let cutoff = if self.common.prune { cutoff } else { i64::MAX };
        s.price(self.inst, mv, cutoff)
    }

    /// Charge one evaluation for a solution that was produced whole and never
    /// priced.
    #[inline]
    pub fn charge_unpriced(&mut self) {
        self.charge(1);
    }

    /// Charge evaluations that the Iterated Greedy engine already counted
    /// itself. The IG racer wraps [`crate::solver::Run`], which keeps its own
    /// counter, and settles the difference here after every iteration.
    #[inline]
    pub fn charge_engine(&mut self, evaluations: u64) {
        self.charge(evaluations);
    }

    /// The cheapest feasible position for rejected job `job`, for one
    /// evaluation per position (see [`State::best_insertion`]).
    #[inline]
    pub fn best_insertion(&mut self, s: &State, job: u32) -> Option<(usize, i64)> {
        let mut evaluations: u64 = 0;
        let found = s.best_insertion(self.inst, job, &mut evaluations, self.common.prune);
        self.charge(evaluations);
        found
    }

    /// The greedy construction pass on `s`, charged. With `record`, every
    /// insertion that beats the racer's best is recorded as an improvement,
    /// stamped with the evaluation count at that insertion. The pass is one
    /// indivisible step: on a large instance it can cost far more than a slice.
    pub fn greedy_pass(&mut self, s: &mut State, record: bool) {
        let before = self.common.evals;
        let Common { rng, evals, prune, best, best_cost, best_changed, trace, .. } = &mut *self.common;
        crate::ops::greedy_pass(self.inst, s, rng, evals, *prune, |cost, at, state| {
            if record {
                record_improvement(best, best_cost, best_changed, trace, cost, at, state);
            }
        });
        self.credit -= (self.common.evals - before) as i64;
    }

    /// Record `s` as the racer's best if `cost` beats it, adding a point to
    /// the improvement trace. This says nothing about the solution the method
    /// is working on: a method may record a candidate it does not keep, so it
    /// reports its current cost separately, through `set_cur_cost`.
    pub fn note(&mut self, cost: i64, s: &State) {
        let Common { evals, best, best_cost, best_changed, trace, .. } = &mut *self.common;
        record_improvement(best, best_cost, best_changed, trace, cost, *evals, s);
    }

    /// Report the cost of the solution the method is working on.
    #[inline]
    pub fn set_cur_cost(&mut self, cost: i64) {
        self.common.cur_cost = cost;
        self.common.cur_changed = true;
    }

    /// Report what the method is doing: a [`crate::race::status`] key and its
    /// argument.
    pub fn status(&mut self, key: u32, arg: u32) {
        self.common.status_key = key;
        self.common.status_arg = arg;
    }

    /// The method has nothing left to try, which is not the same as running
    /// out of budget. Leaves `key` and `arg` as the racer's final status.
    pub fn finish(&mut self, key: u32, arg: u32) {
        self.common.done = true;
        self.status(key, arg);
    }

    pub fn rng(&mut self) -> &mut Rng {
        &mut self.common.rng
    }

    #[inline]
    pub fn inst(&self) -> &'a Instance {
        self.inst
    }

    /// Evaluations this racer has spent so far.
    #[inline]
    pub fn spent(&self) -> u64 {
        self.common.evals
    }

    /// Whether cutoff pruning is on for this racer.
    #[inline]
    pub fn prune(&self) -> bool {
        self.common.prune
    }

    /// The racer's best cost so far.
    #[inline]
    pub fn best_cost(&self) -> i64 {
        self.common.best_cost
    }

    /// The cost last reported through `set_cur_cost`.
    #[inline]
    pub fn cur_cost(&self) -> i64 {
        self.common.cur_cost
    }
}

/// The one place a racer's best is updated. A free function over the fields
/// it needs, so the greedy pass can call it while the PRNG and the counter are
/// borrowed.
fn record_improvement(
    best: &mut State,
    best_cost: &mut i64,
    best_changed: &mut bool,
    trace: &mut Vec<(u64, i64)>,
    cost: i64,
    at: u64,
    s: &State,
) {
    if cost < *best_cost {
        *best_cost = cost;
        best.clone_from(s);
        *best_changed = true;
        trace.push((at, cost));
    }
}

#[cfg(test)]
mod tests {
    /// No file in `race/` other than this one may write to an evaluation
    /// counter. Comment lines are exempt.
    #[test]
    fn accounting_is_confined_to_this_file() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/race");
        let mut offenders = Vec::new();
        let mut checked = 0;
        for entry in std::fs::read_dir(&dir).expect("read race/") {
            let path = entry.expect("dir entry").path();
            if path.extension().is_none_or(|e| e != "rs") || path.file_name().is_some_and(|f| f == "ctx.rs") {
                continue;
            }
            checked += 1;
            let text = std::fs::read_to_string(&path).expect("read source");
            for (i, line) in text.lines().enumerate() {
                let code = line.trim_start();
                if code.starts_with("//") {
                    continue;
                }
                if code.contains("evals +=") || code.contains("evals =") || code.contains("evaluations +=") {
                    offenders.push(format!("{}:{}: {}", path.display(), i + 1, code.trim()));
                }
            }
        }
        assert!(checked >= 6, "expected the method files in {}, found {checked}", dir.display());
        assert!(offenders.is_empty(), "budget accounting must go through Ctx, but found:\n{}", offenders.join("\n"));
    }
}
