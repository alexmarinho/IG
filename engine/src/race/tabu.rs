//! Tabu search, with and without diversification.
//!
//! After a greedy construction, every iteration scans the shared neighbourhood
//! (see [`super::scan`]) and commits the cheapest admissible move, *even when
//! it makes the solution worse*: that is how tabu search walks out of a local
//! optimum. To keep it from walking straight back, the job a move touched is
//! tabu for the next [`TENURE`] iterations. A tabu move is still admissible if
//! it would beat the best solution found so far (the aspiration rule).
//!
//! With `div` set (the method the pages call "tabudiv"), every
//! [`DIV_EVERY`]-th iteration is a diversification instead of a scan: the 30%
//! of scheduled jobs that have been in the schedule longest are rejected and
//! made tabu for [`TENURE_DIV`] iterations, which throws the search into a
//! different region.

use super::scan::best_neighbor;
use super::{status, Common, Ctx};
use crate::eval::State;
use crate::instance::Instance;
use crate::ops::Move;

/// Iterations a job stays tabu after a move touched it. Also what the page
/// shows as this method's parameter.
pub const TENURE: u32 = 8;
/// Iterations a job stays tabu after a diversification rejected it.
const TENURE_DIV: u32 = 12;
/// One diversification every this many iterations.
const DIV_EVERY: u32 = 45;

pub struct TabuState {
    div: bool,
    building: bool,
    cur: State,
    iter: u32,
    /// diversifications so far
    jumps: u32,
    /// `tabu_until[j] > iter` while job `j` is tabu
    tabu_until: Vec<u32>,
    /// the iteration at which job `j` last entered the schedule by insertion
    /// (0 for the jobs the construction placed)
    age: Vec<u32>,
    /// the rejected set of `cur`, refreshed after every move
    rejected: Vec<u32>,
    /// scratch for `diversify`: `(age << 32) | job`, sorted
    by_age: Vec<u64>,
}

impl TabuState {
    pub fn new(inst: &Instance, div: bool, common: &mut Common) -> TabuState {
        let n = inst.n();
        let cur = State::all_rejected(inst);
        common.status_key = status::CONSTRUCTING_GREEDY;
        common.phase_arg = TENURE;
        TabuState {
            div,
            building: true,
            cur,
            iter: 0,
            jumps: 0,
            tabu_until: vec![0; n],
            age: vec![0; n],
            rejected: Vec::with_capacity(n),
            by_age: Vec::with_capacity(n),
        }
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
            self.building = false;
            return;
        }

        while ctx.has_credit() {
            self.iter += 1;
            if self.div && self.iter.is_multiple_of(DIV_EVERY) {
                self.diversify(ctx);
                continue;
            }
            let spent_before = ctx.spent();
            let (iter, cur, tabu_until) = (self.iter, &self.cur, &self.tabu_until);
            let best_so_far = ctx.best_cost();
            // Aspiration: a tabu move is admissible only if it beats the best.
            let mut admit =
                |mv: Move, cost: i64| !(tabu_until[cur.touched_job(mv) as usize] > iter && cost >= best_so_far);
            match best_neighbor(ctx, cur, &self.rejected, i64::MAX, &mut admit) {
                Some((mv, cost)) => {
                    let job = self.cur.touched_job(mv) as usize;
                    self.cur.apply(ctx.inst(), mv);
                    // The scan's winner priced below the cutoff, so its price
                    // was exact and the move must land on it.
                    debug_assert_eq!(self.cur.total(), cost, "apply disagreed with price for {mv:?}");
                    self.cur.rejected_into(&mut self.rejected);
                    self.tabu_until[job] = self.iter + TENURE;
                    if matches!(mv, Move::Insert { .. }) {
                        self.age[job] = self.iter;
                    }
                    ctx.note(cost, &self.cur);
                    ctx.set_cur_cost(cost);
                    if !self.div {
                        ctx.status(status::ITERATION, self.iter);
                    }
                }
                None => {
                    // Every candidate was tabu. The list expires, so a later
                    // slice may find one again. A scan that priced nothing,
                    // though, never will (an instance with no jobs), and
                    // would otherwise spin without spending budget.
                    if ctx.spent() == spent_before {
                        ctx.finish(status::STUCK_LOCAL, self.iter);
                    }
                    break;
                }
            }
        }
    }

    /// Reject the 30% of scheduled jobs that entered the schedule longest ago
    /// (at least one), and make them tabu for `TENURE_DIV` iterations. The
    /// result was never priced, so it costs one evaluation.
    fn diversify(&mut self, ctx: &mut Ctx) {
        // Oldest first, ties by job index, so that the choice depends on the
        // state alone. An insertion sort: the standard library's sort would
        // add several kilobytes to the WebAssembly the pages download, and
        // this runs once every `DIV_EVERY` iterations between full scans.
        self.by_age.clear();
        self.by_age.extend(self.cur.order.iter().map(|&j| ((self.age[j as usize] as u64) << 32) | j as u64));
        for i in 1..self.by_age.len() {
            let key = self.by_age[i];
            let mut p = i;
            while p > 0 && self.by_age[p - 1] > key {
                self.by_age[p] = self.by_age[p - 1];
                p -= 1;
            }
            self.by_age[p] = key;
        }
        let ejected = &self.by_age[..(self.cur.order.len() * 3 / 10).max(1).min(self.by_age.len())];
        for &key in ejected {
            self.tabu_until[key as u32 as usize] = self.iter + TENURE_DIV;
        }
        self.cur.retain(ctx.inst(), |job| !ejected.iter().any(|&key| key as u32 == job));
        self.cur.rejected_into(&mut self.rejected);
        ctx.charge_unpriced();
        self.jumps += 1;
        ctx.set_cur_cost(self.cur.total());
        ctx.status(status::DIVERSIFIED, self.jumps);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::race::{Body, IgConfig, Method, Racer};
    use crate::solver::Accept;
    use crate::testing::{brute, instance};

    /// Twelve jobs over three setup families, with release and due dates tight
    /// enough that tardiness bites, rejection costs low enough that some jobs
    /// stay out, and two hard deadlines that make some moves infeasible. The
    /// pinned run below depends on every number here.
    fn fixture() -> Instance {
        instance(
            "tabudiv-fixture",
            3,
            2,
            &[(0, 1, 5, 7), (0, 2, 6, 2), (1, 0, 4, 6), (1, 2, 1, 9), (2, 0, 2, 3), (2, 1, 3, 4)],
            10,
            &[
                (0, 10, 0, 15, 2, 120, 400),
                (1, 8, 5, 30, 3, 90, 400),
                (0, 6, 0, 12, 1, 140, 400),
                (2, 7, 2, 20, 4, 60, 95),
                (1, 4, 0, 9, 5, 150, 400),
                (2, 9, 12, 26, 1, 70, 400),
                (0, 5, 18, 40, 2, 110, 400),
                (1, 11, 3, 33, 2, 80, 400),
                (2, 3, 7, 17, 6, 130, 400),
                (0, 12, 20, 55, 1, 100, 400),
                (1, 6, 9, 24, 3, 75, 120),
                (2, 8, 1, 28, 2, 95, 400),
            ],
        )
    }

    fn run(m: Method, seed: u32, budget: u64, slice: i64, prune: Option<bool>) -> Racer {
        let inst = fixture();
        let mut r = Racer::new(&inst, m, seed, budget, IgConfig { d: 4, accept: Accept::Current, permute: true });
        if let Some(p) = prune {
            r.common.prune = p;
        }
        let mut guard = 0;
        while !r.common.done {
            r.advance(&inst, slice);
            guard += 1;
            assert!(guard < 5_000_000, "racer never finished");
        }
        r
    }

    fn body(r: &Racer) -> &TabuState {
        match &r.body {
            Body::Tabu(s) => s,
            _ => panic!("not a tabu racer"),
        }
    }

    const GOLD_SEED: u32 = 3;

    /// A fixed instance, seed and budget, and the exact expected run. The
    /// first ten trace points are the greedy construction, one per improving
    /// insertion; the rest are the tabu search.
    #[test]
    fn tabudiv_golden_run() {
        let r = run(Method::TabuDiv, GOLD_SEED, 60_000, 4096, None);
        let b = body(&r);
        assert_eq!(r.common.evals, 60_014, "evaluations");
        assert_eq!(r.common.best_cost, 486, "best cost (deci-units)");
        assert_eq!(b.iter, 449, "iterations");
        assert_eq!(b.jumps, 9, "diversifications");
        assert_eq!(
            r.common.trace,
            vec![
                (1, 1133),
                (3, 1075),
                (6, 971),
                (10, 900),
                (20, 856),
                (26, 812),
                (33, 799),
                (41, 785),
                (50, 750),
                (60, 690),
                (213, 568),
                (355, 540),
                (497, 535),
                (639, 506),
                (777, 503),
                (915, 501),
                (1057, 498),
                (5067, 489),
                (5205, 486),
            ],
            "improvement trace"
        );
        assert_eq!(r.common.status_key, status::BUDGET_EXHAUSTED);
        assert_eq!(r.common.phase_arg, TENURE);
        assert_eq!(brute(&fixture(), &r.common.best.order), Some(r.common.best_cost));
    }

    #[test]
    fn slice_size_invariance() {
        let a = run(Method::TabuDiv, GOLD_SEED, 60_000, 1_000_000_000, None);
        let b = run(Method::TabuDiv, GOLD_SEED, 60_000, 137, None);
        let c = run(Method::TabuDiv, GOLD_SEED, 60_000, 1, None);
        for x in [&b, &c] {
            assert_eq!(a.common.evals, x.common.evals);
            assert_eq!(a.common.best_cost, x.common.best_cost);
            assert_eq!(a.common.trace, x.common.trace);
            assert_eq!(a.common.best.order, x.common.best.order);
            assert_eq!(body(&a).iter, body(x).iter);
            assert_eq!(body(&a).jumps, body(x).jumps);
        }
    }

    #[test]
    fn pruning_changes_nothing_observable() {
        for method in [Method::Tabu, Method::TabuDiv] {
            let on = run(method, 7, 40_000, 512, Some(true));
            let off = run(method, 7, 40_000, 512, Some(false));
            assert_eq!(on.common.evals, off.common.evals);
            assert_eq!(on.common.best_cost, off.common.best_cost);
            assert_eq!(on.common.trace, off.common.trace);
            assert_eq!(on.common.best.order, off.common.best.order);
            assert_eq!(body(&on).iter, body(&off).iter);
        }
    }

    /// The two variants are different searches: only one diversifies.
    #[test]
    fn tabudiv_differs_from_tabu() {
        let d = run(Method::TabuDiv, GOLD_SEED, 60_000, 4096, None);
        let t = run(Method::Tabu, GOLD_SEED, 60_000, 4096, None);
        assert_eq!(body(&t).jumps, 0, "plain tabu must never diversify");
        assert!(body(&d).jumps > 0);
        assert_ne!(d.common.trace, t.common.trace);
        assert_eq!(t.common.status_key, status::BUDGET_EXHAUSTED);
    }

    /// A racer stops at its budget, overshooting by at most one scan.
    #[test]
    fn budget_overshoot_is_bounded_by_one_scan() {
        let r = run(Method::TabuDiv, 3, 20_000, 4096, None);
        assert!(r.common.evals >= 20_000);
        // a full scan over 12 jobs prices at most n(n+1) + n + n² + n² moves
        assert!(r.common.evals < 20_000 + 4 * 12 * 13, "overshoot {}", r.common.evals);
    }

    /// A diversification rejects the jobs that have been scheduled longest,
    /// three in ten of them, and they cannot come straight back.
    #[test]
    fn diversification_ejects_the_oldest_three_in_ten() {
        let inst = fixture();
        let mut r =
            Racer::new(&inst, Method::TabuDiv, 5, u64::MAX, IgConfig { d: 4, accept: Accept::Current, permute: true });
        let mut seen = 0;
        while seen < 5 {
            let before = body(&r).cur.order.clone();
            let ages: Vec<u32> = body(&r).age.clone();
            let jumps = body(&r).jumps;
            // one iteration at a time: a slice of one evaluation
            r.advance(&inst, 1);
            let b = body(&r);
            if b.jumps == jumps {
                continue;
            }
            seen += 1;
            let ejected: Vec<u32> = before.iter().copied().filter(|j| !b.cur.order.contains(j)).collect();
            assert_eq!(ejected.len(), (before.len() * 3 / 10).max(1));
            let oldest_kept = b.cur.order.iter().map(|&j| ages[j as usize]).min().unwrap_or(u32::MAX);
            for &j in &ejected {
                assert!(ages[j as usize] <= oldest_kept, "ejected job {j} was not among the oldest");
                assert_eq!(b.tabu_until[j as usize], b.iter + TENURE_DIV);
            }
            // the survivors keep their order
            let survivors: Vec<u32> = before.iter().copied().filter(|j| !ejected.contains(j)).collect();
            assert_eq!(b.cur.order, survivors);
            assert_eq!(brute(&inst, &b.cur.order), Some(b.cur.total()));
            assert_eq!(r.common.status_key, status::DIVERSIFIED);
        }
    }
}
