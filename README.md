# Iterated Greedy Scheduling

**A metaheuristic from a 2015 thesis, rebuilt in Rust and running in your
browser.** [Watch the four-minute film on how it works and run the solver
live →](https://alexmarinho.github.io/IG/)

[![Iterated Greedy, destroy and rebuild: a still from the film, linking to the live page](docs/assets/hero-poster-en.png)](https://alexmarinho.github.io/IG/)

One machine, a queue of orders, and a price for every choice: changeovers
between product families, lateness against promised dates, and the option to
turn an order away. Which orders should run, in what order, and which should
be refused? Formally, single-machine scheduling with job rejection,
sequence-dependent family setups, release dates and weighted tardiness — the
order acceptance and scheduling family, `1 | rⱼ, sᵢⱼ | Σ wⱼTⱼ + rejection`.

A Rust core scores candidate schedules at ~20M evaluations/s/core and also
compiles to WebAssembly, plus a single-file Python implementation with no
runtime dependencies that mirrors it exactly and keeps it honest.

On the 44 MaScLib instances, under a uniform 45s × 3 seeds protocol, it matches
or beats the published best-known value on 37. Documented adaptive runs raise
that to 40, including two new best-knowns. Protocols, per-instance numbers and
the negative results are in [`RESULTS.md`](RESULTS.md).

## Run it

```bash
git clone https://github.com/alexmarinho/IG && cd IG
python3 python/ig_scheduler.py solve masclib/NCOS_01.csv --seconds 3
```

```text
NCOS_01: n=8 best=800 iters=119177 evals=3218727 (1073k evals/s) t=3.00s
  performed 2 / rejected 6
```

`best=800` is the published best-known for that instance. Six of the eight jobs
are rejected on purpose — turning them away costs less than the setup,
processing and lateness of running them. That trade-off is the problem.

The Rust engine, same semantics, considerably faster:

```bash
cd engine && cargo run --release -- solve ../masclib/NCOS_01.csv --seconds 3
```

## Read

- [`docs/algorithm.md`](docs/algorithm.md) — the model, the loop, the dynamic deadline
- [`RESULTS.md`](RESULTS.md) — every instance, the protocol, what did not work
- [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) — how the pieces fit together
- An interactive explanation runs the same WebAssembly engine in a browser:
  <https://alexmarinho.github.io/IG/>

## What the 2015 thesis contributed

- **An Iterated Greedy for a machine that may refuse work.** Destruction sends
  jobs to the rejected set, reconstruction brings back only the ones that pay,
  and a swap step trades a rejected job for a scheduled one.
- **A deadline that moves with the sequence.** Earlier work turned a job away
  when lateness alone cost more than refusing it. The thesis counts setup,
  processing and lateness together. Setup depends on the job that runs before,
  so the break-even date changes as the schedule changes.
- **Results on the published benchmark.** Of 44 instances, 36 matched the
  best-known value and two improved on it.
- **Two ideas left as future work, both confirmed here.** Destroy more while the
  search stagnates and less once it moves again: this is now the adaptive ramp,
  which closes `STC_NCOS_51`, `STC_NCOS_51a` and `STC_NCOS_41a` exactly. Stop
  recalculating at the first idle gap: this is now the incremental evaluator
  that makes the engine fast.

The thesis itself is [`docs/monografia-2015.pdf`](docs/monografia-2015.pdf) (in
Portuguese); the adaptive runs are in
[`RESULTS.md`](RESULTS.md#closing-the-long-standing-stagnation-cases--adaptive-destruction).

## Metaheuristics meet LLMs

The same structure — accept or refuse work, sequence it, pay for every switch —
shows up in serving AI models, so the repository also asks what a 2015
metaheuristic has to say about today's AI systems:

- **Can an LLM write a better operator?** [`factory/`](factory/) lets language
  models evolve the algorithm's destroy step, FunSearch-style. Under a success
  criterion registered before the runs, they did not beat random destruction.
  The null result is kept as the baseline
  ([`RESULTS.md`](RESULTS.md#the-llm-heuristic-factory)).
- **Is model serving a scheduling problem?** [`masclib-llm/`](masclib-llm/)
  re-reads the benchmark instances as requests queued on one GPU, where a
  changeover is a model swap and a rejection is a request routed to a paid
  cloud API. [`docs/gpu-serving.md`](docs/gpu-serving.md) maps that territory.
- **Does a GPU help?** [`gpu/`](gpu/) runs thousands of searches in lockstep.
  It is correct, and still slower than one CPU core for a single instance.

## Layout

```
engine/    Rust core — native CLI and WebAssembly target
python/    one file, zero dependencies, the reference implementation
masclib/   the 44 benchmark instances
docs/      the published page and the written explanation
studio/    browser analytics workspace and notebooks
legacy/    the original 2015–2017 project, preserved unchanged
```

`masclib-gpu/`, `masclib-domains/` and `masclib-llm/` hold generated workloads;
`factory/` and `gpu/` hold research prototypes. Each has its own README.

## Verify

```bash
cd engine && cargo test --release      # unit, golden and race tests
python3 python/test_ig_scheduler.py    # the reference implementation agrees
```

Both run in CI on every push.

## When not to use this

Reach for something else if your shop has parallel or heterogeneous machines,
if jobs have multi-operation routings, or if you need a real-time dispatcher
reacting to live events — this solves one machine, offline.

For small instances where you need a *proven* optimum rather than a very good
schedule, use an exact solver such as CP-SAT or MILP.

The GPU replica fleet is a correctness prototype and is currently slower than
the CPU engine for single-instance search. The first evolved destroy operators
did not beat uniform random destruction on held-out instances; that negative
result is kept as the baseline rather than removed.

## License

GPL-3.0 — see [`LICENSE.txt`](LICENSE.txt). Citation metadata and the 2015
thesis reference are in [`CITATION.cff`](CITATION.cff). The thesis and its
original VBA implementation are archived on Zenodo:
[doi:10.5281/zenodo.25414024](https://doi.org/10.5281/zenodo.25414024).
