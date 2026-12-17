//! The Rust engine against the Python reference (`python/ig_scheduler.py`):
//! the same sequences must cost the same, on real instances of each kind
//! (without setups, with setup times and costs, and synthetic GPU serving).
//! The expected costs were computed by the Python implementation.

use ig_core::solver::State;
use ig_core::Instance;
use std::path::PathBuf;

fn load(rel: &str) -> Instance {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join(rel);
    Instance::parse(&path).expect("parse instance")
}

/// Append the jobs in order through the incremental API; total in deci-units.
fn price_append(inst: &Instance, order: &[u32]) -> i64 {
    let mut s = State::all_rejected(inst);
    for &jid in order {
        let pos = s.order.len();
        assert!(s.try_insert(inst, jid, pos).is_some(), "append must be feasible");
        s.insert(inst, jid, pos);
    }
    s.total()
}

#[test]
fn matches_python_reference_costs() {
    let cases: Vec<(&str, Vec<u32>, i64)> = vec![
        ("masclib/NCOS_01.csv", vec![0, 1, 2, 3, 4, 5, 6, 7], 29600),
        ("masclib/NCOS_31.csv", vec![0, 1, 2, 3, 4, 5, 6, 7, 8, 9], 444400),
        ("masclib/STC_NCOS_31.csv", vec![5, 1, 9, 3, 7, 0, 12, 20], 670150),
        ("masclib-gpu/GPU_RUSH_60.csv", vec![3, 1, 4, 5], 69925),
    ];
    for (path, order, expected) in cases {
        let inst = load(path);
        let got = price_append(&inst, &order);
        assert_eq!(got, expected, "cost mismatch on {path}");
    }
}

/// The search reaches the best-known cost on a small instance.
#[test]
fn reaches_best_known_on_ncos_11() {
    let inst = load("masclib/NCOS_11.csv");
    let out = ig_core::solve(
        &inst,
        &ig_core::Params {
            d: 2,
            d_max: 0,
            accept: ig_core::Accept::Current,
            permute: true,
            seconds: 10.0,
            target: Some(2022),
            seed: 1,
        },
    );
    assert_eq!(out.best_cost, 20220, "expected best-known 2022 (deci 20220)");
}

/// The format can describe several machines (RESOURCE rows) and several ways
/// to run a job (MODE rows). This engine schedules one machine, so such files
/// are refused rather than read as something else.
#[test]
fn rejects_multi_resource_files() {
    let txt = "RESOURCE|NAMES,RESOURCE_ID,SETUP_MATRIX_ID,INITIAL_SETUP_STATE,CAPACITY,START_MIN\n\
               RESOURCE,0,0,0,1,0\n\
               RESOURCE,1,1,0,1,0\n";
    let err = Instance::parse_str(txt).unwrap_err();
    assert!(err.contains("multi-resource"), "unexpected error: {err}");
}

#[test]
fn rejects_multi_mode_files() {
    let txt =
        "MODE|NAMES,ACTIVITY_ID,MODE_ID,RESOURCE_ID,MODE_COST,PROCESSING_TIME,START_MIN,END_MAX,UNPERFORMED_COST\n\
               MODE,0,0,0,0,5,0,100,10\n\
               MODE,0,1,1,0,3,0,100,10\n";
    let err = Instance::parse_str(txt).unwrap_err();
    assert!(err.contains("MODE rows"), "unexpected error: {err}");
}
