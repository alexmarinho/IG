//! Shared helpers for the unit tests: small hand-written instances, an
//! independent evaluator to check the incremental one against, and a random
//! walk over solutions.

use crate::eval::State;
use crate::instance::{Instance, Job};
use crate::rng::Rng;

/// One job of a hand-written instance: `(family, processing, release, due,
/// tardiness weight, rejection cost, hard deadline)`. Money is in deci-units.
pub(crate) type JobSpec = (usize, i64, i64, i64, i64, i64, i64);

/// Build an instance from tables. `setups` lists `(from, to, time, cost)`;
/// pairs it does not list cost nothing. Every job has the same `mode_cost`.
pub(crate) fn instance(
    name: &str,
    n_states: usize,
    init_state: usize,
    setups: &[(usize, usize, i64, i64)],
    mode_cost: i64,
    jobs: &[JobSpec],
) -> Instance {
    let mut setup_t = vec![0i64; n_states * n_states];
    let mut setup_c = vec![0i64; n_states * n_states];
    for &(from, to, time, cost) in setups {
        setup_t[from * n_states + to] = time;
        setup_c[from * n_states + to] = cost;
    }
    Instance {
        name: name.into(),
        jobs: jobs
            .iter()
            .enumerate()
            .map(|(id, &(fam, p, rel, due, w, rej, end_max))| Job {
                id,
                fam,
                p,
                rel,
                due,
                w,
                e: 0,
                mode_cost,
                rej,
                end_max,
            })
            .collect(),
        n_states,
        init_state,
        setup_t,
        setup_c,
    }
}

/// Setup times and costs between three families, asymmetric and non-zero, so
/// the changed setup on each side of an edit matters.
pub(crate) const THREE_FAMILIES: [(usize, usize, i64, i64); 6] =
    [(0, 1, 5, 7), (0, 2, 9, 11), (1, 0, 4, 6), (1, 2, 6, 8), (2, 0, 2, 3), (2, 1, 3, 4)];

/// Three jobs, two of one family, with deadlines that never bind.
pub(crate) fn tiny() -> Instance {
    instance(
        "tiny",
        3,
        2,
        &[(0, 1, 5, 7), (1, 0, 4, 6), (2, 0, 2, 3), (2, 1, 3, 4)],
        10,
        &[(0, 10, 0, 15, 2, 50, 1000), (1, 8, 5, 30, 3, 60, 1000), (0, 6, 0, 12, 1, 40, 1000)],
    )
}

/// Seven jobs over three families where the hard deadlines do bind: most
/// orders of all seven are infeasible, so the pricers' `None` is exercised.
pub(crate) fn tight() -> Instance {
    instance(
        "tight",
        3,
        2,
        &THREE_FAMILIES,
        10,
        &[
            (0, 10, 0, 15, 2, 50, 28),
            (1, 8, 5, 30, 3, 60, 40),
            (0, 6, 0, 12, 1, 40, 30),
            (2, 7, 2, 20, 4, 55, 34),
            (1, 4, 0, 9, 5, 70, 22),
            (2, 9, 12, 26, 1, 35, 60),
            (0, 5, 18, 40, 2, 45, 52),
        ],
    )
}

/// Six jobs where some cost terms are negative: a revenue written as a
/// negative mode cost, and one setup that pays. Exact cutoff pruning does not
/// apply to such an instance.
pub(crate) fn revenue() -> Instance {
    let mut inst = instance(
        "revenue",
        2,
        0,
        &[(0, 1, 3, -15), (1, 0, 2, 20)],
        0,
        &[
            (0, 5, 0, 6, 10, 0, 200),
            (1, 4, 0, 8, 10, 0, 200),
            (0, 6, 0, 20, 10, 0, 200),
            (1, 3, 4, 12, 20, 30, 200),
            (0, 7, 0, 25, 5, 0, 200),
            (1, 2, 9, 15, 30, 10, 200),
        ],
    );
    for (job, revenue) in inst.jobs.iter_mut().zip([500, 300, 200, 400, 100, 250]) {
        job.mode_cost = -revenue;
    }
    inst
}

/// The objective, evaluated from scratch with none of the caches: total cost
/// of scheduling `order` and rejecting every other job, or `None` when a job
/// would finish after its hard deadline.
pub(crate) fn brute(inst: &Instance, order: &[u32]) -> Option<i64> {
    let mut t = 0i64;
    let mut state = inst.init_state;
    let mut scheduled = vec![false; inst.n()];
    let mut cost = 0i64;
    for &jid in order {
        let j = &inst.jobs[jid as usize];
        scheduled[jid as usize] = true;
        let setup = inst.setup_t(state, j.fam);
        let finish = (t + setup).max(j.rel) + j.p;
        if finish > j.end_max {
            return None;
        }
        cost += inst.setup_c(state, j.fam) + j.mode_cost + (finish - j.due).max(0) * j.w;
        t = finish;
        state = j.fam;
    }
    for (jid, &kept) in scheduled.iter().enumerate() {
        if !kept {
            cost += inst.jobs[jid].rej;
        }
    }
    Some(cost)
}

/// One random feasible step of a walk over solutions: insert a rejected job,
/// swap one in, or remove one. A step that would be infeasible is skipped.
pub(crate) fn random_edit(inst: &Instance, s: &mut State, rng: &mut Rng) {
    let rejected = s.rejected();
    let scheduled = s.order.len();
    match rng.below(3) {
        0 if !rejected.is_empty() => {
            let jid = rejected[rng.below(rejected.len())];
            let pos = rng.below(scheduled + 1);
            if s.try_insert(inst, jid, pos).is_some() {
                s.insert(inst, jid, pos);
            }
        }
        1 if !rejected.is_empty() && scheduled > 0 => {
            let jid = rejected[rng.below(rejected.len())];
            let pos = rng.below(scheduled);
            if s.try_replace(inst, jid, pos).is_some() {
                s.replace(inst, jid, pos);
            }
        }
        _ if scheduled > 0 => {
            let pos = rng.below(scheduled);
            if s.try_remove_within(inst, pos, i64::MAX).is_some() {
                s.remove(inst, pos);
            }
        }
        _ => {}
    }
}

/// The cutoff contract of every pricer (see `crate::eval`): given the exact
/// price and the price under `cutoff`, a candidate cheaper than the cutoff is
/// priced exactly, and anything else is `None` or a lower bound at or above
/// the cutoff.
pub(crate) fn assert_within_contract(exact: Option<i64>, within: Option<i64>, cutoff: i64) {
    match exact {
        Some(e) if e < cutoff => assert_eq!(within, Some(e), "a winner must be priced exactly"),
        _ => {
            if let Some(w) = within {
                assert!(w >= cutoff, "loser reported below cutoff: {w} < {cutoff}");
                if let Some(e) = exact {
                    assert!(w <= e, "lower bound exceeded true cost: {w} > {e}");
                }
            }
        }
    }
}
