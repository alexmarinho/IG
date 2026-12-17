//! Anytime traces of the six race methods — greedy, descent, tabu, tabu with
//! diversification, the memetic AMA and the Iterated Greedy — on one instance,
//! timed on the wall clock. The arena (`arena/`) uses them to put the
//! metaheuristics on the same quality-versus-time axes as the LLM optimizers.
//!
//! ```text
//! cargo run --release --example race_trace -- ../masclib/NCOS_31.csv --seconds 10 --seed 1
//! cargo run --release --example race_trace -- ../masclib/NCOS_41.csv --seconds 600 --method ig
//! ```
//!
//! Prints one JSON line per method:
//! `{"instance":…,"method":…,"seed":…,"points":[[seconds, evaluations, cost], …]}`,
//! with a point every time the best cost improves and a final point when the
//! method stops (budget, or a constructive method that is simply done). Costs are
//! in data units, like every other output of the engine.

use ig_core::race::{IgConfig, Racer, METHODS, NO_COST};
use ig_core::{Accept, Instance};
use std::path::Path;
use std::time::Instant;

/// Evaluations per `advance` call: small enough that the clock is read often,
/// large enough that reading it costs nothing measurable.
const SLICE: i64 = 4096;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let usage = "usage: race_trace <instance.csv> [--seconds 5] [--seed 1] [--method ig]";
    let path = args.first().expect(usage);
    let val = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let seconds: f64 = val("--seconds").and_then(|v| v.parse().ok()).unwrap_or(5.0);
    let seed: u32 = val("--seed").and_then(|v| v.parse().ok()).unwrap_or(1);
    let only = val("--method");
    let inst = Instance::parse(Path::new(path)).expect("parse instance");
    let ig = IgConfig { d: 2, accept: Accept::Current, permute: true };

    for &method in METHODS.iter() {
        if only.as_deref().is_some_and(|m| m != method.id()) {
            continue;
        }
        // An evaluation budget no method reaches: the clock is the only limit.
        let mut racer = Racer::new(&inst, method, seed, 1 << 50, ig);
        let t0 = Instant::now();
        let mut points: Vec<(f64, u64, i64)> = Vec::new();
        let mut last = NO_COST;
        loop {
            racer.advance(&inst, SLICE);
            let el = t0.elapsed().as_secs_f64();
            let best = racer.common.best_cost;
            if best < last {
                points.push((el, racer.common.evals, best));
                last = best;
            }
            if racer.common.done || el >= seconds {
                points.push((el, racer.common.evals, best));
                break;
            }
        }
        let pts: Vec<String> = points
            .iter()
            .map(|(t, e, c)| format!("[{t:.6},{e},{}]", *c as f64 / 10.0))
            .collect();
        println!(
            "{{\"instance\":\"{}\",\"method\":\"{}\",\"seed\":{seed},\"points\":[{}]}}",
            inst.name,
            method.id(),
            pts.join(",")
        );
    }
}
