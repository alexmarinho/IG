# arena — metaheuristics vs. language models

[`factory/`](../factory/) asks whether a language model can *write* a better
operator for the Iterated Greedy. The arena asks the blunter question: put a
model in the optimizer's seat and race it against the metaheuristics, on the
same instances, under rules that can be audited after the fact.

Four Claude models took part on 17 and 18 December 2026 — Fable 5.2, Opus 5.5,
Sonnet 5.5 and Haiku 5.5 — in 120 runs. Every prompt, every call and every schedule they
produced is kept under [`runs/`](runs/). The numbers, with their protocols, are
in [RESULTS.md → the arena](../RESULTS.md#the-arena-metaheuristics-vs-language-models).

## Three ways to put a model in the loop

| mode | the model | the engine | compared against |
|---|---|---|---|
| **direct** | proposes complete schedules: up to 8 per step, 10 steps | prices each one exactly and returns a per-job timeline of the step's best | six metaheuristics, 10 s × 3 seeds; the Iterated Greedy for 600 s × 3 |
| **guided** | chooses which 1–8 scheduled jobs to destroy, each of 25 iterations | repairs greedily, exactly like `python/ig_scheduler.py`, and keeps the result as the current schedule | 400 runs of the same loop with *random* destruction, from the same start |
| **codegen** | writes one Python solver (standard library only) without ever running it | runs it for 10 s on one core, seeds 1–3 | the Python Iterated Greedy, same budget |

*Direct* is OPRO-style optimization with white-box feedback. *Guided* changes
one thing in the Iterated Greedy — who picks the jobs to destroy — so its
effect can be measured one-to-one. *Codegen* is the "write me a solver" request
people actually make.

## The rules

- **One window.** A model's only tool is [`oracle.py`](oracle.py) (or, in
  codegen, a single file write). The brief it prints holds the model, the
  objective and the full instance data. No repository, no web, no code
  execution — arithmetic is done by reasoning. The prompt forbids the rest and
  the audit checks it.
- **Audited.** The oracle logs every call with a timestamp (`calls.jsonl`); the
  count must equal the tool calls the agent made. Deviations are annotated per
  run in [`results/agents.json`](results/agents.json), together with tokens and
  wall-clock time.
- **Exact prices.** The oracle asserts, on every candidate, that its own
  timeline agrees with the reference implementation to the deci-unit. Schedules
  quoted as records are re-priced by the Rust engine as well
  (`engine/examples/reprice.rs`) and checked in CI
  ([`results/records.json`](results/records.json), `test_arena.py`).
- **No targets.** A model never sees a best-known value. It is told to use the
  whole budget unless it is certain it has reached the optimum.
- **Blind control.** `--blind SEED` gives the model an isomorphic copy of the
  instance: job and family ids shuffled, no name. Costs are unchanged, so a
  blind run compares one-to-one with a named one; the log keeps the submitted
  ids and the same schedules in the instance's own ids.

## Reproduce

Any agent that can run one shell command at a time can take part. Initialise a
run, give the agent [`agent_prompt.txt`](agent_prompt.txt) with `{RUN}` set to
the run's path, and read the result:

```bash
python3 arena/oracle.py init arena/runs/my-run --mode direct --instance masclib/NCOS_31.csv --model my-model
python3 arena/oracle.py status arena/runs/my-run
# the same, disguised: shuffled ids, no instance name (keep the name out of the folder too)
python3 arena/oracle.py init arena/runs/blind-x1 --mode direct --instance masclib/NCOS_41.csv --model my-model --blind 7
```

For codegen, `arena/codegen.py init`, then
[`agent_prompt_codegen.txt`](agent_prompt_codegen.txt), then
`arena/codegen.py eval arena/runs/<run>`. The baselines and the write-up are
plain scripts:

```bash
python3 arena/baselines.py --out arena/results/guided-random.json   # 400 random-destruction runs
python3 arena/baselines.py --out arena/results/guided-random-100.json --iters 100 --instances NCOS_41 STC_NCOS_41a
python3 arena/codegen.py baseline --out arena/results/codegen-ig-python.json
cd engine && cargo run --release --example race_trace -- ../masclib/NCOS_41.csv --seconds 10 --seed 1
python3 arena/analyze.py && python3 arena/plots.py                   # tables and charts
python3 arena/test_arena.py
```

## Files

```
oracle.py        the only tool a model gets (direct and guided)
codegen.py       brief, isolated timed evaluation and the Python IG baseline for codegen
baselines.py     random destruction from the guided start, 400 replicates
polish.py        Iterated Greedy warm-started from a model's best schedule
analyze.py       results/summary.json and results/tables.md
plots.py         the charts in docs/assets/arena-*.svg
runs/            one folder per run: config, every call, every candidate
results/         agent accounting, baselines, race traces, records
```

## Read with care

- **Small samples.** One to four runs per model and instance; the tables
  report what happened, not a distribution.
- **Public instances.** MaScLib has been public since 2015 and the brief names
  the instance, so a model could in principle recall a published value. A
  schedule *better* than anything published cannot be recalled, and the blind
  reruns of the seven large instances matched the named runs (RESULTS.md, "Did
  the models remember?"). The blind copy keeps the numbers, so a model that had
  memorised a file row by row could still recognise it.
- **Models stop early.** The brief allows stopping when certain; many runs
  used fewer steps than allowed. Three guided runs were repeated with one added
  sentence requiring the full budget (`guided100full-*`).
- **Two oracle bugs, fixed 2026-12-18.** Totals of a million or more were
  printed rounded to six digits, and a step with no feasible candidate made the
  next submission crash. The five runs they affected were repeated; the
  originals are kept and marked `excluded` in `results/agents.json`.
- **Generous feedback.** Direct mode returns a per-job timeline, more than a
  black-box optimizer gets.
- **Different clocks.** Model wall-clock includes thinking and tool latency on
  a shared service; metaheuristic time is one dedicated CPU core.
