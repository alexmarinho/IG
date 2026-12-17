//! The WebAssembly interface: plain `extern "C"` functions, no binding
//! generator. A page instantiates the module, writes MaScLib CSV text into
//! its memory, and then steps a run or a race between frames.
//!
//! Instances, runs and the race live in module-level state and are named by
//! the small integers these functions return. Passing an id this module did
//! not return traps. Numbers that can pass 2^32 (evaluation counts) cross as
//! `f64`; costs cross as `f64` in data units.

use std::cell::UnsafeCell;

use crate::instance::Instance;
use crate::race::{IgConfig, Race, RacerSnapshot, N_METHODS};
use crate::solver::{Accept, Run};

struct Registry {
    instances: Vec<Instance>,
    /// `(instance id, run)`
    runs: Vec<(usize, Run)>,
    /// `(instance id, race)`; one race at a time
    race: Option<(usize, Race)>,
}

/// Module-level state. The target has one thread and no export calls back
/// into another, so each export holds the only reference there is.
struct Global<T>(UnsafeCell<T>);

// SAFETY: wasm32-unknown-unknown is single-threaded.
unsafe impl<T> Sync for Global<T> {}

static REGISTRY: Global<Registry> =
    Global(UnsafeCell::new(Registry { instances: Vec::new(), runs: Vec::new(), race: None }));

/// The scalars of the six racers, at a fixed address the page reads directly.
static SNAPSHOT: Global<[RacerSnapshot; N_METHODS]> = Global(UnsafeCell::new([RacerSnapshot::EMPTY; N_METHODS]));

fn registry() -> &'static mut Registry {
    // SAFETY: see `Global`.
    unsafe { &mut *REGISTRY.0.get() }
}

fn snapshot_block() -> &'static mut [RacerSnapshot; N_METHODS] {
    // SAFETY: see `Global`.
    unsafe { &mut *SNAPSHOT.0.get() }
}

fn accept_from(code: u32) -> Accept {
    if code == 1 {
        Accept::Best
    } else {
        Accept::Current
    }
}

/// Allocate `len` bytes for the caller to write into.
#[no_mangle]
pub extern "C" fn wasm_alloc(len: usize) -> *mut u8 {
    let mut buf = Vec::<u8>::with_capacity(len);
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    ptr
}

/// Parse the MaScLib CSV text at `ptr`, which must be a `wasm_alloc(len)`
/// buffer; the buffer is freed. Returns the instance id, or -1 if the text is
/// not a valid instance.
///
/// # Safety
/// `ptr` must come from `wasm_alloc(len)` and hold `len` written bytes.
#[no_mangle]
pub unsafe extern "C" fn inst_load(ptr: *mut u8, len: usize) -> i32 {
    // SAFETY: the caller got `ptr` from `wasm_alloc(len)` and filled it.
    let bytes = unsafe { Vec::from_raw_parts(ptr, len, len) };
    let Ok(text) = String::from_utf8(bytes) else {
        return -1;
    };
    match Instance::parse_str(&text) {
        Ok(inst) => {
            let r = registry();
            r.instances.push(inst);
            (r.instances.len() - 1) as i32
        }
        Err(_) => -1,
    }
}

/// Number of jobs in an instance.
#[no_mangle]
pub extern "C" fn inst_n(inst_id: i32) -> i32 {
    registry().instances[inst_id as usize].n() as i32
}

/// Start an Iterated Greedy run and build its initial solution. `accept` is 0
/// for current, 1 for best; `permute` is 1 for on. Returns the run id.
#[no_mangle]
pub extern "C" fn run_new(inst_id: i32, d: u32, accept: u32, permute: u32, seed: u32) -> i32 {
    let r = registry();
    let inst = &r.instances[inst_id as usize];
    let run = Run::new(inst, d as usize, accept_from(accept), permute == 1, seed as u64);
    r.runs.push((inst_id as usize, run));
    (r.runs.len() - 1) as i32
}

/// Run `iters` iterations. Returns 1 if the best solution improved.
#[no_mangle]
pub extern "C" fn run_step(run_id: i32, iters: u32) -> i32 {
    let r = registry();
    let (inst_id, run) = &mut r.runs[run_id as usize];
    let inst = &r.instances[*inst_id];
    run.step(inst, iters as u64) as i32
}

/// Best cost so far, in data units.
#[no_mangle]
pub extern "C" fn run_best_cost(run_id: i32) -> f64 {
    registry().runs[run_id as usize].1.best.total() as f64 / 10.0
}

#[no_mangle]
pub extern "C" fn run_iters(run_id: i32) -> f64 {
    registry().runs[run_id as usize].1.iterations as f64
}

#[no_mangle]
pub extern "C" fn run_evals(run_id: i32) -> f64 {
    registry().runs[run_id as usize].1.evaluations as f64
}

/// Number of jobs in the best sequence.
#[no_mangle]
pub extern "C" fn run_best_len(run_id: i32) -> i32 {
    registry().runs[run_id as usize].1.best.order.len() as i32
}

/// Write the best sequence, `run_best_len` job indices, at `out`.
///
/// # Safety
/// `out` must have room for `run_best_len(run_id)` values.
#[no_mangle]
pub unsafe extern "C" fn run_best_write(run_id: i32, out: *mut u32) {
    let order = &registry().runs[run_id as usize].1.best.order;
    // SAFETY: the caller allocated room for `run_best_len` values at `out`.
    unsafe {
        std::ptr::copy_nonoverlapping(order.as_ptr(), out, order.len());
    }
}

/// Drop every run. Instances stay loaded.
#[no_mangle]
pub extern "C" fn runs_clear() {
    registry().runs.clear();
}

// The race. The page steps the six racers in turn, on one thread, a slice of
// evaluations each. A racer's result does not depend on the slice size or on
// the order of the turns, so nothing would change by running them in parallel.
//
// Nothing here allocates per slice: the scalar block is a static, and the two
// order blocks are allocated once by `race_new`. The page takes the three
// addresses after `race_new` and reads the memory directly after each
// `race_snapshot`.

/// Start a race of the six methods on an instance, replacing any previous
/// race. The budget of evaluations per racer crosses as two halves. `d`,
/// `accept` and `permute` configure the Iterated Greedy racer, as in
/// `run_new`. Returns the number of racers, or -1 for an unknown instance.
#[no_mangle]
pub extern "C" fn race_new(
    inst_id: i32,
    seed: u32,
    budget_lo: u32,
    budget_hi: u32,
    d: u32,
    accept: u32,
    permute: u32,
) -> i32 {
    let r = registry();
    if inst_id < 0 || inst_id as usize >= r.instances.len() {
        return -1;
    }
    let inst = &r.instances[inst_id as usize];
    let budget = ((budget_hi as u64) << 32) | budget_lo as u64;
    let ig = IgConfig { d: d as usize, accept: accept_from(accept), permute: permute == 1 };
    r.race = Some((inst_id as usize, Race::new(inst, seed, budget, ig)));
    *snapshot_block() = [RacerSnapshot::EMPTY; N_METHODS];
    N_METHODS as i32
}

/// Advance racer `m` by about `slice` evaluations and return how many it
/// spent. That can be more than `slice`: a step in progress is never cut
/// short, and the excess is taken out of the racer's next slices.
#[no_mangle]
pub extern "C" fn race_step(m: u32, slice: u32) -> u32 {
    let r = registry();
    let Some((inst_id, race)) = &mut r.race else {
        return 0;
    };
    let inst = &r.instances[*inst_id];
    race.step(inst, m, slice as i64) as u32
}

/// Refresh the scalar block. `flags` bit 0 also refreshes the current
/// sequences, bit 1 the best sequences.
#[no_mangle]
pub extern "C" fn race_snapshot(flags: u32) {
    if let Some((_, race)) = &mut registry().race {
        race.snapshot(snapshot_block(), flags);
    }
}

/// Address of the scalar block: one 64-byte `RacerSnapshot` per racer. It
/// never moves.
#[no_mangle]
pub extern "C" fn race_snapshot_ptr() -> *const u8 {
    SNAPSHOT.0.get() as *const u8
}

/// Address of the current sequences: `n` job indices per racer. Valid until
/// the next `race_new` or `race_clear`.
#[no_mangle]
pub extern "C" fn race_orders_ptr() -> *const u32 {
    match &registry().race {
        Some((_, race)) => race.orders.as_ptr(),
        None => core::ptr::null(),
    }
}

/// Address of the best sequences, laid out like the current ones.
#[no_mangle]
pub extern "C" fn race_best_ptr() -> *const u32 {
    match &registry().race {
        Some((_, race)) => race.best.as_ptr(),
        None => core::ptr::null(),
    }
}

/// Copy racer `m`'s improvement trace from point `from` on, at most `cap`
/// points, to `out` as `(evaluations, cost in data units)` pairs of `f64`.
/// Returns the number of points written.
///
/// # Safety
/// `out` must have room for `cap` pairs.
#[no_mangle]
pub unsafe extern "C" fn race_trace_write(m: u32, from: u32, out: *mut f64, cap: u32) -> u32 {
    let Some((_, race)) = &registry().race else {
        return 0;
    };
    let trace = race.trace(m);
    let from = from as usize;
    if from >= trace.len() {
        return 0;
    }
    let n = (trace.len() - from).min(cap as usize);
    for (k, &(at, cost)) in trace[from..from + n].iter().enumerate() {
        // SAFETY: the caller allocated room for `cap` pairs at `out`.
        unsafe {
            *out.add(2 * k) = at as f64;
            *out.add(2 * k + 1) = cost as f64 / 10.0;
        }
    }
    n as u32
}

/// Drop the race.
#[no_mangle]
pub extern "C" fn race_clear() {
    registry().race = None;
    *snapshot_block() = [RacerSnapshot::EMPTY; N_METHODS];
}
