//! Determinism pins: the exact outcome of fixed-seed runs on real instances.
//!
//! Every published number in this repository (a benchmark row, a race on the
//! page, a trace in the film) is reproducible only while a seed keeps meaning
//! the same run. The unit tests pin each method on a small synthetic fixture;
//! these pin the paths those fixtures cannot reach: the engine itself over
//! thousands of iterations, the whole six-method race on a MaScLib instance,
//! and the sampled neighbourhood scan that only large instances use.
//!
//! If a change is *meant* to alter the search, these numbers have to be
//! re-recorded on purpose. If it is a refactor, they must not move.

use ig_core::race::{IgConfig, Method, Race, Racer, METHODS};
use ig_core::solver::{Accept, Run};
use ig_core::Instance;
use std::path::PathBuf;

fn load(rel: &str) -> Instance {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join(rel);
    Instance::parse(&path).expect("parse instance")
}

/// FNV-1a 64 over a whole improvement trace, so a pin covers every point of
/// the history (evaluation stamp and cost) without spelling out hundreds.
fn trace_hash(trace: &[(u64, i64)]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &(at, cost) in trace {
        for v in [at, cost as u64] {
            for b in v.to_le_bytes() {
                h ^= b as u64;
                h = h.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
    }
    h
}

const IG: IgConfig = IgConfig { d: 2, accept: Accept::Current, permute: true };

/// The engine the benchmark was measured with, stepped a fixed number of
/// iterations: construction cost and evaluations, then final best, total
/// evaluations and live incumbent. Covers both acceptance rules, the adaptive
/// destruction ramp, the no-swap configuration used on the 500-job set, and
/// instances with and without setup families. The last case is a published
/// result: the iteration on which `STC_NCOS_41a` reaches its best-known value.
#[test]
fn the_engine_replays_exactly_from_a_seed() {
    struct Case {
        instance: &'static str,
        d: usize,
        d_max: usize,
        accept: Accept,
        permute: bool,
        seed: u64,
        iterations: u64,
        /// (best cost, evaluations) right after the construction
        built: (i64, u64),
        /// (best cost, evaluations, incumbent cost, jobs scheduled) at the end
        end: (i64, u64, i64, usize),
    }
    let cases = [
        Case {
            instance: "masclib/NCOS_31.csv",
            d: 2,
            d_max: 2,
            accept: Accept::Current,
            permute: true,
            seed: 1,
            iterations: 3000,
            built: (130_300, 3_452),
            end: (95_100, 1_092_616, 95_700, 74),
        },
        Case {
            instance: "masclib/STC_NCOS_15.csv",
            d: 2,
            d_max: 2,
            accept: Accept::Best,
            permute: true,
            seed: 5,
            iterations: 3000,
            built: (184_850, 545),
            end: (176_120, 975_132, 176_120, 24),
        },
        Case {
            instance: "masclib/STC_NCOS_31.csv",
            d: 2,
            d_max: 6,
            accept: Accept::Current,
            permute: true,
            seed: 9,
            iterations: 3000,
            built: (154_550, 3_119),
            end: (66_150, 1_210_971, 71_150, 75),
        },
        Case {
            instance: "masclib/STC_NCOS_61.csv",
            d: 50,
            d_max: 50,
            accept: Accept::Current,
            permute: false,
            seed: 1,
            iterations: 40,
            built: (16_660_430, 125_250),
            end: (14_950_450, 1_076_250, 14_950_450, 500),
        },
        Case {
            instance: "masclib-gpu/GPU_RUSH_60.csv",
            d: 3,
            d_max: 3,
            accept: Accept::Current,
            permute: true,
            seed: 2,
            iterations: 2000,
            built: (15_505, 2_082),
            end: (12_045, 1_357_476, 12_615, 53),
        },
        // RESULTS.md, "adaptive destruction": the 2015 acceptance rule for this
        // instance (destroy the best solution) with the ramp reaches the
        // best-known value, 18,579, on exactly this iteration.
        Case {
            instance: "masclib/STC_NCOS_41a.csv",
            d: 2,
            d_max: 60,
            accept: Accept::Best,
            permute: true,
            seed: 10,
            iterations: 3638,
            built: (200_730, 4_135),
            end: (185_790, 6_596_532, 185_790, 85),
        },
    ];
    for c in cases {
        let inst = load(c.instance);
        let mut run = Run::new_adaptive(&inst, c.d, c.d_max, c.accept, c.permute, c.seed);
        assert_eq!((run.best.total(), run.evaluations), c.built, "{} construction", c.instance);
        run.step(&inst, c.iterations);
        assert_eq!(
            (run.best.total(), run.evaluations, run.cur.total(), run.best.order.len()),
            c.end,
            "{} after {} iterations",
            c.instance,
            c.iterations
        );
        assert_eq!(run.iterations, c.iterations);
    }
}

/// The whole race on a MaScLib instance, round-robin as the page's worker runs
/// it: per method, the evaluations spent, the best cost, and the full trace.
#[test]
fn the_race_replays_exactly_from_a_seed() {
    // (method, evaluations, best cost in deci-units, trace points, trace hash)
    let expected: [(&str, u64, i64, usize, u64); 6] = [
        ("greedy", 210, 22_220, 20, 0x643e_f057_04e1_fd76),
        ("descent", 1_010, 20_220, 21, 0xbeeb_2821_b708_ef17),
        ("tabu", 30_210, 20_220, 21, 0xbeeb_2821_b708_ef17),
        ("tabudiv", 30_211, 20_220, 22, 0x5e0d_c402_86da_2cb7),
        ("ama", 30_018, 20_220, 4, 0xff6a_f40e_d405_a38f),
        ("ig", 30_006, 20_220, 5, 0xb76c_5fd0_0b33_caf2),
    ];
    let inst = load("masclib/NCOS_11.csv");
    let mut race = Race::new(&inst, 2026, 30_000, IG);
    loop {
        let mut live = false;
        for m in 0..METHODS.len() {
            if !race.racers[m].common.done {
                race.step(&inst, m as u32, 1024);
                live = true;
            }
        }
        if !live {
            break;
        }
    }
    for (m, &(id, evals, best, points, hash)) in expected.iter().enumerate() {
        let c = &race.racers[m].common;
        assert_eq!(METHODS[m].id(), id);
        assert_eq!(c.evals, evals, "{id} evaluations");
        assert_eq!(c.best_cost, best, "{id} best cost");
        assert_eq!(c.trace.len(), points, "{id} trace length");
        assert_eq!(trace_hash(&c.trace), hash, "{id} trace");
    }
}

/// Past 240 jobs, Descent and both Tabu variants stop enumerating the whole
/// neighbourhood and price a fixed number of random moves per scan instead.
/// That path draws from the PRNG inside the scan, so its draw order is part of
/// the search, and no small fixture reaches it. Pinned here on the two 500-job
/// shapes (with and without setup families).
#[test]
fn the_sampled_scan_replays_exactly_from_a_seed() {
    // (instance, method, evaluations, best cost, trace points, trace hash)
    let expected: [(&str, Method, u64, i64, usize, u64); 6] = [
        ("masclib/STC_NCOS_61.csv", Method::Descent, 134_246, 16_689_880, 502, 0xf463_fe65_b991_bf90),
        ("masclib/STC_NCOS_61.csv", Method::Tabu, 601_771, 14_950_450, 512, 0x24dc_5047_837c_659d),
        ("masclib/STC_NCOS_61.csv", Method::TabuDiv, 604_894, 14_950_450, 513, 0x9978_8694_c5e4_4cfb),
        ("masclib/NCOS_61.csv", Method::Descent, 461_023, 12_693_650, 544, 0x8ea9_12c2_6352_3b2f),
        ("masclib/NCOS_61.csv", Method::Tabu, 604_978, 12_693_650, 518, 0x5d22_74f7_64c8_f44a),
        ("masclib/NCOS_61.csv", Method::TabuDiv, 604_936, 12_693_650, 514, 0x8724_ad29_54df_632d),
    ];
    for (instance, method, evals, best, points, hash) in expected {
        let inst = load(instance);
        assert!(inst.n() > 240, "{instance} must be large enough to sample");
        let mut r = Racer::new(&inst, method, 7, 600_000, IG);
        while !r.common.done {
            r.advance(&inst, 4096);
        }
        let c = &r.common;
        let id = method.id();
        assert_eq!(c.evals, evals, "{instance} {id} evaluations");
        assert_eq!(c.best_cost, best, "{instance} {id} best cost");
        assert_eq!(c.trace.len(), points, "{instance} {id} trace length");
        assert_eq!(trace_hash(&c.trace), hash, "{instance} {id} trace");
    }
}
