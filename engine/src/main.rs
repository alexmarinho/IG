//! The `ig` command line: solve one instance, or run the search on every
//! instance of a benchmark and compare with the best-known costs.

use ig_core::{solve, Accept, Instance, Params};
use rayon::prelude::*;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "usage:
  ig solve <instance.csv> [--seconds 5] [--d 2] [--dmax 0] [--accept current|best] [--no-permute] [--seed 1] [--target COST]
  ig validate <masclib_dir> <benchmark.json> [--seconds 2] [--runs 1] [--d 2] [--dmax 0] [--accept current|best] [--no-permute] [--seed 1]";

/// What went wrong, and whether it was the command line (exit status 2, with
/// the usage) or the run (exit status 1).
enum Failure {
    Usage(String),
    Run(String),
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("solve") => cmd_solve(&args[1..]),
        Some("validate") => cmd_validate(&args[1..]),
        Some("-h" | "--help" | "help") => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Some(other) => Err(Failure::Usage(format!("unknown command `{other}`"))),
        None => Err(Failure::Usage("no command given".into())),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(Failure::Usage(message)) => {
            eprintln!("error: {message}\n{USAGE}");
            ExitCode::from(2)
        }
        Err(Failure::Run(message)) => {
            eprintln!("error: {message}");
            ExitCode::from(1)
        }
    }
}

/// The parsed command line of either command.
#[derive(Debug)]
struct Options {
    /// Positional arguments, in order.
    paths: Vec<PathBuf>,
    d: usize,
    d_max: usize,
    accept: Accept,
    permute: bool,
    seconds: f64,
    seed: u64,
    /// `solve` only, in data units.
    target: Option<i64>,
    /// `validate` only.
    runs: u64,
}

/// Parse the arguments after the command name. `flags` lists the flags the
/// command accepts; anything else is an error, as is a flag given twice or a
/// value that does not parse.
fn parse_options(args: &[String], flags: &[&str], default_seconds: f64) -> Result<Options, Failure> {
    let mut o = Options {
        paths: Vec::new(),
        d: 2,
        d_max: 0,
        accept: Accept::Current,
        permute: true,
        seconds: default_seconds,
        seed: 1,
        target: None,
        runs: 1,
    };
    let mut seen: Vec<&str> = Vec::new();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        if !arg.starts_with("--") {
            o.paths.push(PathBuf::from(arg));
            continue;
        }
        let flag = arg.as_str();
        if !flags.contains(&flag) {
            return Err(Failure::Usage(format!("unknown option `{flag}`")));
        }
        if seen.contains(&flag) {
            return Err(Failure::Usage(format!("`{flag}` is given twice")));
        }
        seen.push(flag);
        if flag == "--no-permute" {
            o.permute = false;
            continue;
        }
        let value = it.next().ok_or_else(|| Failure::Usage(format!("`{flag}` needs a value")))?;
        let bad = |what: &str| Failure::Usage(format!("`{flag} {value}`: expected {what}"));
        match flag {
            "--d" => o.d = value.parse().ok().filter(|&d| d >= 1).ok_or_else(|| bad("a whole number of at least 1"))?,
            "--dmax" => o.d_max = value.parse().map_err(|_| bad("a whole number"))?,
            "--accept" => {
                o.accept = match value.as_str() {
                    "current" => Accept::Current,
                    "best" => Accept::Best,
                    _ => return Err(bad("`current` or `best`")),
                }
            }
            "--seconds" => {
                o.seconds = value
                    .parse()
                    .ok()
                    .filter(|s: &f64| s.is_finite() && *s >= 0.0)
                    .ok_or_else(|| bad("a number of seconds"))?
            }
            "--seed" => o.seed = value.parse().map_err(|_| bad("a whole number"))?,
            "--target" => o.target = Some(value.parse().map_err(|_| bad("a whole cost in data units"))?),
            "--runs" => {
                o.runs = value.parse().ok().filter(|&r| r >= 1).ok_or_else(|| bad("a whole number of at least 1"))?
            }
            _ => unreachable!("every accepted flag is handled"),
        }
    }
    Ok(o)
}

fn load(path: &Path) -> Result<Instance, Failure> {
    Instance::parse(path).map_err(Failure::Run)
}

fn cmd_solve(args: &[String]) -> Result<(), Failure> {
    let flags = ["--seconds", "--d", "--dmax", "--accept", "--no-permute", "--seed", "--target"];
    let o = parse_options(args, &flags, 5.0)?;
    let [path] = &o.paths[..] else {
        return Err(Failure::Usage("`solve` takes one instance file".into()));
    };
    let inst = load(path)?;
    let params = Params {
        d: o.d,
        d_max: o.d_max,
        accept: o.accept,
        permute: o.permute,
        seconds: o.seconds,
        target: o.target,
        seed: o.seed,
    };
    let out = solve(&inst, &params);
    println!(
        "{}: n={} best={} iters={} evals={} ({:.2} Mevals/s) t={:.2}s",
        inst.name,
        inst.n(),
        out.best_cost as f64 / 10.0,
        out.iterations,
        out.evaluations,
        out.evaluations as f64 / out.elapsed / 1e6,
        out.elapsed
    );
    let performed = out.best_order.len();
    println!("  performed {} / rejected {}", performed, inst.n() - performed);
    Ok(())
}

/// One benchmark instance's outcome.
struct Row {
    name: String,
    n: usize,
    /// best cost found over the runs, in deci-units
    found: i64,
    /// best-known cost, in data units
    known: i64,
}

fn cmd_validate(args: &[String]) -> Result<(), Failure> {
    let flags = ["--seconds", "--runs", "--d", "--dmax", "--accept", "--no-permute", "--seed"];
    let o = parse_options(args, &flags, 2.0)?;
    let [dir, bench_path] = &o.paths[..] else {
        return Err(Failure::Usage("`validate` takes an instance folder and a benchmark file".into()));
    };
    let text =
        std::fs::read_to_string(bench_path).map_err(|e| Failure::Run(format!("{}: {e}", bench_path.display())))?;
    let bench: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| Failure::Run(format!("{}: {e}", bench_path.display())))?;
    let entries = bench
        .as_object()
        .ok_or_else(|| Failure::Run(format!("{}: expected an object of instances", bench_path.display())))?;
    // Each entry is `[n, best-known cost, ...]`.
    let mut cases: Vec<(String, i64)> = Vec::with_capacity(entries.len());
    for (name, entry) in entries {
        let known = entry
            .get(1)
            .and_then(serde_json::Value::as_i64)
            .ok_or_else(|| Failure::Run(format!("{}: `{name}` has no best-known cost", bench_path.display())))?;
        cases.push((name.clone(), known));
    }
    cases.sort();

    let rows = cases
        .par_iter()
        .map(|(name, known)| {
            let inst = load(&dir.join(format!("{name}.csv")))?;
            // The 500-job instances are many identical jobs: as in the 2015
            // runs, they get a larger destruction and no swap pass.
            let large = inst.n() >= 500;
            let mut found = i64::MAX;
            for run in 0..o.runs {
                let params = Params {
                    d: if large { 50 } else { o.d },
                    d_max: o.d_max,
                    accept: o.accept,
                    permute: o.permute && !large,
                    seconds: o.seconds,
                    target: Some(*known),
                    seed: o.seed + run * 1000,
                };
                found = found.min(solve(&inst, &params).best_cost);
            }
            Ok(Row { name: name.clone(), n: inst.n(), found, known: *known })
        })
        .collect::<Result<Vec<Row>, Failure>>()?;

    let (mut matched, mut improved, mut gap_sum) = (0, 0, 0.0);
    println!("{:<14} {:>5} {:>10} {:>10} {:>8}", "instance", "n", "found", "best2015", "gap%");
    for r in &rows {
        let gap = 100.0 * (r.found as f64 / 10.0 - r.known as f64) / r.known as f64;
        gap_sum += gap.max(0.0);
        let mark = match r.found.cmp(&(r.known * 10)) {
            std::cmp::Ordering::Less => {
                improved += 1;
                " ✨ NEW BEST"
            }
            std::cmp::Ordering::Equal => {
                matched += 1;
                " ✓"
            }
            std::cmp::Ordering::Greater => "",
        };
        let (name, n, found, known) = (&r.name, r.n, r.found as f64 / 10.0, r.known);
        println!("{name:<14} {n:>5} {found:>10.1} {known:>10} {gap:>8.2}{mark}");
    }
    println!(
        "\nmatched-or-beat best-known: {}/{} (improved: {improved})  mean gap {:.3}%",
        matched + improved,
        rows.len(),
        gap_sum / rows.len().max(1) as f64
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [&str; 8] = ["--seconds", "--runs", "--d", "--dmax", "--accept", "--no-permute", "--seed", "--target"];

    fn parse(args: &str) -> Result<Options, String> {
        let args: Vec<String> = args.split_whitespace().map(String::from).collect();
        parse_options(&args, &ALL, 5.0).map_err(|f| match f {
            Failure::Usage(m) | Failure::Run(m) => m,
        })
    }

    #[test]
    fn defaults() {
        let o = parse("a.csv").ok().unwrap();
        assert_eq!(o.paths, [PathBuf::from("a.csv")]);
        assert_eq!((o.d, o.d_max, o.permute, o.seconds, o.seed, o.target, o.runs), (2, 0, true, 5.0, 1, None, 1));
        assert_eq!(o.accept, Accept::Current);
    }

    #[test]
    fn every_flag_is_read() {
        let o = parse("--d 3 a.csv --dmax 8 --accept best --seconds 0.5 --seed 9 --target 9420 --runs 4 --no-permute")
            .ok()
            .unwrap();
        assert_eq!(o.paths, [PathBuf::from("a.csv")]);
        assert_eq!(
            (o.d, o.d_max, o.permute, o.seconds, o.seed, o.target, o.runs),
            (3, 8, false, 0.5, 9, Some(9420), 4)
        );
        assert_eq!(o.accept, Accept::Best);
    }

    /// `--no-permute` takes no value, so it works anywhere, including last.
    #[test]
    fn no_permute_works_as_the_last_argument() {
        assert!(!parse("a.csv --no-permute").ok().unwrap().permute);
        assert!(!parse("--no-permute a.csv").ok().unwrap().permute);
    }

    #[test]
    fn mistakes_are_errors_not_defaults() {
        for (args, expected) in [
            ("a.csv --secs 2", "unknown option `--secs`"),
            ("a.csv --seconds", "needs a value"),
            ("a.csv --seconds two", "a number of seconds"),
            ("a.csv --seconds -1", "a number of seconds"),
            ("a.csv --d 0", "at least 1"),
            ("a.csv --accept worst", "`current` or `best`"),
            ("a.csv --target 80.5", "a whole cost"),
            ("a.csv --seed 1 --seed 2", "given twice"),
        ] {
            let err = parse(args).err().unwrap_or_else(|| panic!("`{args}` was accepted"));
            assert!(err.contains(expected), "`{args}`: {err}");
        }
    }

    #[test]
    fn a_command_only_accepts_its_own_flags() {
        let args: Vec<String> = ["a.csv", "--runs", "3"].map(String::from).to_vec();
        let solve_flags = ["--seconds", "--target"];
        assert!(matches!(parse_options(&args, &solve_flags, 5.0), Err(Failure::Usage(m)) if m.contains("--runs")));
    }
}
