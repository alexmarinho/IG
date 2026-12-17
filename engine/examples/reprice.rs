//! Prices one complete schedule with the engine's own evaluator: the jobs in the
//! order given are performed, every other job is rejected. The arena
//! (`arena/`) uses it to re-check, in Rust, every schedule it quotes as a record.
//!
//! ```text
//! cargo run --release --example reprice -- ../masclib/NCOS_41.csv 12,70,37,…
//! ```
//!
//! Job ids are 0-based rows of the instance file. Prints the total cost in data
//! units, or `infeasible` (and exits 1) if a job would break its deadline.

use ig_core::{Instance, State};
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let usage = "usage: reprice <instance.csv> <comma-separated job ids>";
    let inst = Instance::parse(Path::new(args.first().expect(usage))).expect("instance");
    let order: Vec<u32> = args
        .get(1)
        .expect(usage)
        .split(',')
        .map(|t| t.trim().parse().expect("job id"))
        .collect();
    let mut s = State::all_rejected(&inst);
    for (pos, &jid) in order.iter().enumerate() {
        assert!((jid as usize) < inst.n() && !s.in_seq[jid as usize], "bad or repeated job id {jid}");
        if s.try_insert(&inst, jid, pos).is_none() {
            println!("infeasible");
            std::process::exit(1);
        }
        s.insert(&inst, jid, pos);
    }
    println!("{}", s.total() as f64 / 10.0);
}
