//! The race, end to end: all six methods on real MaScLib instances, through
//! the public `Race`, round-robin as the pages run them.

use ig_core::race::{IgConfig, Race, RacerSnapshot, METHODS, N_METHODS};
use ig_core::solver::Accept;
use ig_core::Instance;
use std::path::PathBuf;

fn load(rel: &str) -> Instance {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join(rel);
    Instance::parse(&path).expect("parse instance")
}

const IG: IgConfig = IgConfig { d: 2, accept: Accept::Current, permute: true };

/// Step every racer in turn until all have finished.
fn finish(inst: &Instance, race: &mut Race, slice: i64) {
    for _ in 0..1_000_000 {
        let mut live = false;
        for m in 0..N_METHODS {
            if !race.racers[m].common.done {
                race.step(inst, m as u32, slice);
                live = true;
            }
        }
        if !live {
            return;
        }
    }
    panic!("a racer never finished");
}

fn run(inst: &Instance, seed: u32, budget: u64, slice: i64) -> Race {
    let mut race = Race::new(inst, seed, budget, IG);
    finish(inst, &mut race, slice);
    race
}

/// The objective from its definition, with nothing shared with the engine:
/// schedule `order` as early as possible, reject the rest. `None` if a job
/// finishes after its hard deadline.
fn objective(inst: &Instance, order: &[u32]) -> Option<i64> {
    let (mut t, mut state, mut cost) = (0i64, inst.init_state, 0i64);
    let mut scheduled = vec![false; inst.n()];
    for &jid in order {
        let job = &inst.jobs[jid as usize];
        assert!(!scheduled[jid as usize], "job {jid} scheduled twice");
        scheduled[jid as usize] = true;
        let finish = (t + inst.setup_t(state, job.fam)).max(job.rel) + job.p;
        if finish > job.end_max {
            return None;
        }
        cost += inst.setup_c(state, job.fam) + job.mode_cost + (finish - job.due).max(0) * job.w;
        t = finish;
        state = job.fam;
    }
    Some(cost + inst.jobs.iter().filter(|job| !scheduled[job.id]).map(|job| job.rej).sum::<i64>())
}

/// Every racer's best is a feasible schedule that costs what the racer says,
/// on instances whose deadlines never bind and on two whose deadlines bind
/// for every job.
#[test]
fn every_racer_reports_a_feasible_schedule_at_its_true_cost() {
    for (file, budget) in [
        ("masclib/NCOS_11.csv", 60_000),
        ("masclib-domains/SURGERY_BLOCK_40.csv", 200_000),
        ("masclib-domains/KITCHEN_SERVICE_60.csv", 200_000),
    ] {
        let inst = load(file);
        for seed in [1, 2, 3] {
            let race = run(&inst, seed, budget, 4096);
            for (m, method) in METHODS.iter().enumerate() {
                let c = &race.racers[m].common;
                assert!(!c.best.order.is_empty(), "{file} seed {seed}: {} found nothing", method.id());
                assert_eq!(
                    objective(&inst, &c.best.order),
                    Some(c.best_cost),
                    "{file} seed {seed}: {} reported a schedule that is late or costs something else",
                    method.id()
                );
            }
        }
    }
}

/// Every racer spends budget and improves at least once. Greedy is one
/// construction and stops; the others run out the budget.
#[test]
fn all_six_racers_run() {
    let inst = load("masclib/NCOS_11.csv");
    let race = run(&inst, 7, 40_000, 2048);
    for (m, method) in METHODS.iter().enumerate() {
        let c = &race.racers[m].common;
        assert!(c.evals > 0, "{} spent nothing", method.id());
        assert!(c.done, "{} never finished", method.id());
        assert!(!c.trace.is_empty(), "{} recorded no improvement", method.id());
    }
}

/// Each method draws from its own stream, so no two produce the same run.
#[test]
fn the_racers_are_independent_runs() {
    let inst = load("masclib/NCOS_31.csv");
    let race = run(&inst, 99, 50_000, 4096);
    for (i, a) in race.racers.iter().enumerate() {
        for b in &race.racers[i + 1..] {
            assert_ne!(
                a.common.trace,
                b.common.trace,
                "{} and {} produced the identical run",
                a.common.method.id(),
                b.common.method.id()
            );
        }
    }
}

/// The slice size only decides how often the page redraws: every racer's
/// evaluations, trace and solution are the same at any slice size.
#[test]
fn the_race_does_not_depend_on_the_slice_size() {
    let inst = load("masclib/NCOS_11.csv");
    let reference = run(&inst, 5, 20_000, 1_000_000_000);
    for slice in [1i64, 97, 4096] {
        let race = run(&inst, 5, 20_000, slice);
        for (m, method) in METHODS.iter().enumerate() {
            let a = &reference.racers[m].common;
            let b = &race.racers[m].common;
            assert_eq!(a.evals, b.evals, "{} evals at slice {slice}", method.id());
            assert_eq!(a.trace, b.trace, "{} trace at slice {slice}", method.id());
            assert_eq!(a.best_cost, b.best_cost, "{} best at slice {slice}", method.id());
            assert_eq!(a.best.order, b.best.order, "{} order at slice {slice}", method.id());
        }
    }
}

/// Cutoff pruning skips work and charges for it as if it had been done, so
/// turning it off changes nothing but the wall clock.
#[test]
fn pruning_changes_nothing_but_the_wall_clock() {
    for file in ["masclib/NCOS_31.csv", "masclib-domains/SURGERY_BLOCK_40.csv"] {
        let inst = load(file);
        let pruned = run(&inst, 11, 50_000, 4096);
        let mut plain = Race::new(&inst, 11, 50_000, IG);
        for r in &mut plain.racers {
            assert!(r.common.prune, "pruning is exact on {file}");
            r.common.prune = false;
        }
        finish(&inst, &mut plain, 4096);
        for (m, method) in METHODS.iter().enumerate() {
            let (a, b) = (&pruned.racers[m].common, &plain.racers[m].common);
            assert_eq!(a.evals, b.evals, "{file}: {} evals", method.id());
            assert_eq!(a.trace, b.trace, "{file}: {} trace", method.id());
            assert_eq!(a.best.order, b.best.order, "{file}: {} best", method.id());
        }
    }
}

/// The same seed replays exactly; a different seed is a different race.
#[test]
fn a_race_replays_from_its_seed() {
    let inst = load("masclib/NCOS_11.csv");
    let a = run(&inst, 2026, 30_000, 1024);
    let b = run(&inst, 2026, 30_000, 1024);
    let c = run(&inst, 2027, 30_000, 1024);
    let mut differs = false;
    for m in 0..N_METHODS {
        assert_eq!(a.racers[m].common.trace, b.racers[m].common.trace, "same seed must replay");
        assert_eq!(a.racers[m].common.evals, b.racers[m].common.evals);
        differs |= a.racers[m].common.trace != c.racers[m].common.trace;
    }
    assert!(differs, "a different seed must be a different race");
}

/// The snapshot the page reads each frame: costs in data units, and the
/// order blocks filled to the lengths the scalars give.
#[test]
fn the_snapshot_block_describes_the_race() {
    let inst = load("masclib/NCOS_11.csv");
    let mut race = run(&inst, 3, 25_000, 2048);
    let mut snap = [RacerSnapshot::EMPTY; N_METHODS];
    race.snapshot(&mut snap, 3);
    let n = inst.n();
    for (m, method) in METHODS.iter().enumerate() {
        let c = &race.racers[m].common;
        assert_eq!(snap[m].best_cost, c.best_cost as f64 / 10.0, "{}", method.id());
        assert_eq!(snap[m].evals, c.evals as f64, "{}", method.id());
        assert_eq!(snap[m].best_len as usize, c.best.order.len(), "{}", method.id());
        assert_eq!(snap[m].flags & 1, 1, "{} should be done", method.id());
        let best = &race.best[m * n..m * n + c.best.order.len()];
        assert_eq!(best, &c.best.order[..], "{} best block", method.id());
        let current = &race.orders[m * n..m * n + snap[m].order_len as usize];
        assert_eq!(current, &race.racers[m].incumbent().order[..], "{} current block", method.id());
    }
}
