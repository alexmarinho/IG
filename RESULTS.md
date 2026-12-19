# Results: the modern engines vs. the 2015 baselines

This is the delta document: what the modern engine changes relative to the original 2015/2017 implementations (preserved under [`legacy/`](legacy/)), how it is verified, and what it measures. The algorithm, instances and best-known values originate in a 2015 study ([PDF](docs/monografia-2015.pdf)); the interactive comparison keeps the live instructional view separate from the recorded historical benchmark.

## What changed

| | 2015 Excel/VBA · 2017 Python | This repo (Rust `engine/`, Python `python/`) |
|---|---|---|
| Candidate evaluation | full O(n) schedule recomputation per candidate (plus `deepcopy` state in the 2017 Python) | **incremental**: recompute only downstream of the edit, stop at the first absorbing idle gap — an optimization first proposed as future work in the 2015 study |
| Throughput | VBA: enough for n×30 s budgets; 2017 Python: a few hundred evals/s | **~20M evals/s/core (Rust)**, ~1M (Python rewrite) — roughly *a second here per two hours of the 2017 code* |
| Weights | fractional tardiness weights handled implicitly (VBA) / incorrectly (2017 Python read 0.8 as float but diverged on the 500-job set) | exact **fixed-point deci-units** (×10), no float drift |
| Objective semantics | undocumented corner cases | recovered and documented: setup cost + mode cost + weighted tardiness (ASAP timing), rejection cost; earliness fields in the data are *not* part of the 2015 objective (tested and refuted); `benchmark.json` carried one transcription typo vs. the published 2015 results (Table 4.1) (`NCOS_32a`: 14720, not 4720 — fixed) |
| API | GUI-driven runs | library (`Instance`/`State`/`Run`) + CLI (`solve`, `validate`) + WASM exports driving the [live demo](https://alexmarinho.github.io/IG/) |
| Acceptance / params | fixed per-run | `--accept current|best`, `--d`, seeds; d=50 auto on 500-job instances (matching the 2015 experimental setup) |

## How it is tested

Three independent layers, all runnable locally and in [CI](.github/workflows/ci.yml):

1. **Property test vs. a brute-force oracle** (`engine/src/eval.rs`, `incremental_matches_bruteforce`; siblings in `ops.rs`) — 2,000 random edits per fixture, one of them with negative costs; after every edit, every candidate insertion, swap, removal and move must be priced exactly as a from-scratch evaluation prices it. `engine/tests/pins.rs` then replays fixed-seed runs on real instances to the evaluation.
2. **Cross-implementation golden tests** (`engine/tests/golden.rs` ↔ `python/test_ig_scheduler.py`) — both engines price identical fixed sequences on real instances of every flavor (no-setup NCOS, timed-setup STC, cost-only-setup STC, synthetic GPU/LLM) and must agree to the deci-unit.
3. **Benchmark validation** (`cargo run --release -- validate masclib benchmark.json`) — the search must reproduce the 2015 best-known values; CI spot-checks one instance to its exact best known, plus a best-known regression test on `NCOS_11`.

```bash
cd engine && cargo test --release                 # layers 1–2
cargo run --release -- validate ../masclib ../benchmark.json --seconds 45 --runs 3   # layer 3
python3 python/test_ig_scheduler.py               # Python mirror
```

## Measured results (45 s × 3 seeds per instance, single core)

**37/44 instances matched or beat the 2015 best-known values.** On the four 500-job instances the engine matched two references and came within 0.04% on the other two. It also **independently rediscovered improvements on `NCOS_31` (9,490) and `STC_NCOS_32` (24,054)**: the same two instances where the 2015 implementation improved on the published literature values, providing strong evidence of semantic equivalence. The two large remaining gaps (`STC_NCOS_51/51a`, the long-standing stagnation cases from 2015) were later **closed exactly** by the adaptive destruction ramp described below.

<details>
<summary>Full per-instance table</summary>

```
instance           n      found   best2015     gap%
NCOS_01            8      800.0        800     0.00 ✓
NCOS_01a           8      800.0        800     0.00 ✓
NCOS_02           10     2570.0       2570     0.00 ✓
NCOS_02a          10     1210.0       1210     0.00 ✓
NCOS_03           10     6460.0       6460     0.00 ✓
NCOS_03a          10     1690.0       1690     0.00 ✓
NCOS_04           10     1011.0       1011     0.00 ✓
NCOS_04a          10     1008.0       1008     0.00 ✓
NCOS_05           15     1500.0       1500     0.00 ✓
NCOS_05a          15     1500.0       1500     0.00 ✓
NCOS_11           20     2022.0       2022     0.00 ✓
NCOS_11a          20     2006.0       2006     0.00 ✓
NCOS_12           24     6844.0       6844     0.00 ✓
NCOS_12a          24     4270.0       4270     0.00 ✓
NCOS_13           24     3912.0       3912     0.00 ✓
NCOS_13a          24     3441.0       3441     0.00 ✓
NCOS_14           25     6990.0       6990     0.00 ✓
NCOS_14a          25     3195.0       3195     0.00 ✓
NCOS_15           30     3052.0       3052     0.00 ✓
NCOS_15a          30     3035.0       3035     0.00 ✓
NCOS_31           75     9490.0       9510    -0.21 ✨ NEW BEST
NCOS_31a          75     8715.0       8715     0.00 ✓
NCOS_32           75    17310.0      17310     0.00 ✓
NCOS_32a          75    14720.0      14720     0.00 ✓
NCOS_41           90    13513.0      13484     0.22
NCOS_41a          90    10551.0      10539     0.11
NCOS_51          200    36170.0      36170     0.00 ✓
NCOS_51a         200    36170.0      36170     0.00 ✓
NCOS_61          500  1269865.0    1269365     0.04
NCOS_61a         500  1485309.0    1485232     0.01
STC_NCOS_01        8      700.0        700     0.00 ✓
STC_NCOS_01a       8      610.0        610     0.00 ✓
STC_NCOS_15       30    17611.0      17611     0.00 ✓
STC_NCOS_15a      30     5584.0       5584     0.00 ✓
STC_NCOS_31       75     6615.0       6615     0.00 ✓
STC_NCOS_31a      75     7590.0       7590     0.00 ✓
STC_NCOS_32       75    24054.0      24068    -0.06 ✨ NEW BEST
STC_NCOS_32a      75    16798.0      16798     0.00 ✓
STC_NCOS_41       90    43201.0      43201     0.00 ✓
STC_NCOS_41a      90    19032.0      18579     2.44
STC_NCOS_51      200   206155.0     139675    47.60
STC_NCOS_51a     200   214540.0     148230    44.73
STC_NCOS_61      500  1495045.0    1495045     0.00 ✓
STC_NCOS_61a     500  1814605.0    1814605     0.00 ✓

matched-or-beat best-known: 37/44 (improved: 2)  mean gap 2.162%
```

</details>

## New best values found by this engine

Beyond the validation run above, dedicated runs have produced values below the published 2015 best-knowns:

| Instance | 2015 best known | Found | Gap | Evidence |
|---|---|---|---|---|
| `NCOS_31` | 9,510 | **9,420** | **−0.95%** | reached by **6/6 seeds** in 10 s each (`ig solve masclib/NCOS_31.csv --seconds 10 --seed <s>`, ~19M evals/s, Apple-silicon single core) — also found at 9,460 by the WASM build in-browser |
| `STC_NCOS_32` | 24,068 | **24,054** | −0.06% | 45 s × 3-seed validation run |

Both are instances where the 2015 results had already improved on the literature — consistent with the engine being a faithful, faster continuation of the same search. Reproduce with the commands above; improvements on any instance are welcome as issues/PRs with the seed and command line.

## Closing the long-standing stagnation cases — adaptive destruction

Varying the destruction size during the run was flagged as future work in the 2015 study. Implemented as a stagnation-driven ramp (`--dmax`): while the best solution stagnates, the destruction size grows from `d` by +1 every 30 stagnant iterations up to `d_max`, snapping back to `d` on improvement (`Run::new_adaptive`; default off — all previously published numbers remain reproducible).

On the two 200-job instances where both the 2015 VBA (~21% mean error) and this engine's fixed-d search (+45–48%) stagnated, the ramp **lands on the exact best-known values**:

| Instance | Best known | Fixed d (60–90 s) | Adaptive (90 s) | Result |
|---|---|---|---|---|
| `STC_NCOS_51` | 139,675 | 206,155 (+47.6%) | `--dmax 160`: **139,675** in 3/3 runs (also at `--dmax 190`) | **exact, gap closed** |
| `STC_NCOS_51a` | 148,230 | 214,540 (+44.7%) | `--dmax 150`: **148,230**; `--dmax 120`: 148,300 (+0.05%) | **exact, gap closed** |

Reading: these instances (many identical jobs) form one enormous attraction basin — escaping it requires destroying **60–80% of the schedule**, far beyond any fixed d. The same experiment also produced the honest negative result: on fine-grained instances (`NCOS_41` family, the 500-job set) aggressive ramps *hurt* within equal time budgets — over-diversification destroys good structure faster than greedy reconstruction recovers it. Adaptive destruction is medicine for coarse multi-basin landscapes, not a universal upgrade; hence off by default.

**Updated scorecard: 39/44 best-knowns matched or beaten** (including two values below the 2015 records); the five remaining gaps are ≤ 0.34% except `STC_NCOS_41a` (2.44%).

## The LLM heuristic factory

[`factory/`](factory/) evolves the IG's **destroy operator** (which d jobs to remove each iteration) — scored by the Python engine on a train split of MaScLib instances, held-out test split for honesty. Two backends: an offline `local` mutation loop (runs in CI, no API key) and a pluggable `llm` loop (an LLM writes free-form Python operators; DeepSeek by default).

**First engineering finding — destruction must sample, not select.** A deterministic top-d destroy (always removing the highest-scored jobs) scored **8.75%** mean gap vs **4.15%** for random destruction — *worse*, because removing the same jobs every iteration kills the diversification IG depends on. Replacing it with a **standardized-softmax biased sampler** (which degrades to exactly random when scores are equal) restored competitiveness and is the operator interface the factory evolves.

**Evolution result — honest, and a cautionary one.** A `local` run (16 population × 12 generations, 120-iteration budget, seed 7) drove the **training** gap from 4.15% down to 1.16%. But evaluated properly — the winning operator re-scored across 5 seeds on both splits — the picture is sober:

| Split | Random destroy | Evolved operator | Δ |
|---|---|---|---|
| train (4 instances) | 3.15% [1.56–4.24] | 2.65% [1.99–4.14] | **+0.50 pp** |
| test (3 held-out) | 3.73% [2.31–4.77] | 4.53% [3.06–5.54] | **−0.81 pp** |

The operator **overfit its training seed**: the dramatic single-seed training drop shrinks to a modest +0.5 pp mean gain, and it *loses* to random on held-out instances. This is exactly the known failure mode of LLM-driven heuristic design flagged in [our survey](docs/gpu-serving.md) — evolved heuristics overfit the training set — reproduced here in miniature. The infrastructure is correct and end-to-end; the *method* at this scale (linear basis, one seed per candidate, four train instances) does not yet generalize.

**Multi-seed scoring (the first fix) — implemented, and the null got stronger.** `score_candidate(..., seeds=...)` now averages each candidate over several IG seeds, removing the single-trajectory exploit. Re-running the same campaign with 3-seed scoring (`--eval-seeds 3`) still produces a winner that looks good on its evolution seeds (3.32% → 1.78%) but **fails fresh held-out seeds (11–15): train −0.18 pp, test −0.98 pp vs. random**. The honest conclusion sharpens: at this scale, with a linear feature basis, evolved destroy operators do not beat uniform random destruction — which matches the classic Iterated Greedy literature, where random destruction is a famously strong default. The open avenues are richer operator programs via the `llm` backend and a larger, more diverse train split; the factory is the harness for both, and the null result is the baseline any future campaign must clear.

**The real-LLM campaign — three models, and the null holds.** The avenue above was then
run. A `--style structural` prompt was added that asks for a *program* (local variables,
`if`/`elif` regimes, ratios, normalisation) instead of the short weighted-sum expression
the original prompt requested, and seeds the population with programs so the few-shot
elites stop anchoring every child to a linear form. Fifteen campaigns were scored:
three models — `deepseek-v4-flash`, `deepseek-v4-pro` and a locally served
`Qwen3.6-35B` — five evolution seeds each, identical budget (`--gens 2 --pop 4
--eval-seeds 3`), winners re-scored on held-out seeds 11–15. The success criterion was
registered before the runs: *median test Δpp > 0*.

| model | median test Δpp | mean | range | beat random |
|---|---|---|---|---|
| `deepseek-v4-pro` | **−1.673** | −1.493 | −2.639 … −0.393 | 0/5 |
| `deepseek-v4-flash` | −1.536 | −1.361 | −2.314 … −0.421 | 0/5 |
| `Qwen3.6-35B` (local) | −0.916 | −0.806 | −1.547 … **+0.184** | 1/5 |
| **all** | **−1.255** | −1.220 | | **1/15** |

**Verdict: null.** Free-form programs do not beat uniform random destruction here, and
model capability does not rescue them — the ranking is *inverse* to capability and price
(the strongest model scored worst, the free local one best), with within-model spread
several times the between-model difference. That is noise, not a model effect: paying for
the larger model bought nothing measurable.

**What the campaign does establish is sharper than the earlier null.** Train and test are
scored on the *same* fresh seeds; only the instance set differs. Across the fifteen
winners the median gain on the training instances is **+0.645 pp (10/15 beat random)**
while on held-out instances it is **−1.255 pp (1/15)**. The evolved operators therefore
survive unseen *seeds* and fail on unseen *instances*: this is instance-level overfitting,
not the lucky-trajectory exploit that multi-seed scoring already removed. Knowing which
generalisation breaks is what a larger campaign has to attack — a wider, more diverse
train split, not a better model or a longer budget.

**Three harness defects surfaced and were fixed, all of which would have corrupted a paid
campaign.** (1) `llm_compile` accepted a reply that compiled but returned `None` — which a
whole-function reply (`def score(f): …`) produces once wrapped — and the sampler's
`except` turned every job score into `0.0`, i.e. *exactly uniform random destruction*
reported as a winning heuristic; five runs returning byte-identical results was the tell.
(2) The 60-second request timeout made `deepseek-v4-pro` unrunnable: every one of its
runs died mid-campaign, so the strongest model could not be evaluated at all. (3) A single
transient timeout aborted the entire campaign, with no retry — over the ~2,000 calls a
serious campaign needs, that is close to certain. The smoke test now requires a finite
number, whole-function replies are unwrapped instead of nested, the timeout is
configurable (`OPENAI_TIMEOUT`, default 300 s) with three attempts, and a generation that
cannot compile enough children gives up instead of spinning forever.

## GPU fleet (RTX 3090)

First hardware results of [`gpu/fleet_torch.py`](gpu/README.md) — thousands of lockstep IG replicas in PyTorch on an RTX 3090 (torch 2.13, CUDA 13):

| Run | Config | Outcome |
|---|---|---|
| correctness | `verify` on NCOS / STC / GPU instances | fleet pricing **matches the CPU engines to the deci-unit** across all constructed replicas |
| `NCOS_31` (n=75) | R=4,096 · 60 s | reached the 2015 best-known **9,510 at ~11 s**; ~5,000 replica-iters/s, GPU at 100% |
| `STC_NCOS_51a` (n=200) | R=2,048 · `--dmax 150` · 128 s | 173,400 — only 12 fleet iterations ran, far too few for the adaptive ramp; the CPU engine with `--dmax 150` remains the right tool here (exact best-known in 90 s) |
| `GPU_HEAVY_120` | R=4,096 · 62 s | 2,555.4 — the CPU record (2,133.5) stands |

**Honest reading:** v1 proves the *correctness* and the *architecture* (the GPU is fully saturated), but is **kernel-launch-overhead-bound**: aggregate throughput is currently below one optimized CPU core (~20M evals/s). This matches our own survey's prediction — GPUs pay off in the arithmetic-bound regime, which v1's Python-level loops don't reach. The known headroom, in order: `torch.compile`/CUDA graphs (collapse the per-step launch overhead), pricing multiple pending jobs per scan, and larger R. The fleet's *current* practical value is diversity (4,096 simultaneous seeds) and as the scoring harness for the LLM heuristic factory; single-instance speed records stay with the Rust engine for now. Contributions welcome — this is the most improvable file in the repo.

## GPU/LLM instance records

The [GPU/LLM instances](masclib-gpu/) had no published values — these are the inaugural records (this engine, 20 s × 3 seeds, `--dmax 12`; costs in credits). Beat one and open a PR with your seed and command line:

| Instance | Record | Seeds agreeing | Note |
|---|---|---|---|
| `GPU_CALM_40` | **378.5** | 3/3 | all 40 requests served locally — likely optimal |
| `GPU_RUSH_60` | **1,077** | best of 3 (1,077–1,083) | burst traffic; several requests routed to the cloud |
| `GPU_HEAVY_120` | **2,133.5** | best of 3 (2,133.5–2,194.7) | widest seed variance — the most open record |

The [LLM manifests](masclib-llm/) keep the best-knowns of the 44 original MaScLib instances valid under the LLM reading. Bring your own heuristic: entry points in [masclib-llm/README.md](masclib-llm/README.md#test-your-own-heuristics).

## The arena: metaheuristics vs. language models

The factory asked whether a language model can *write* a better operator. [`arena/`](arena/) asks the blunter question: put the model in the optimizer's seat and race it against the metaheuristics on the same instances. Four Claude models — Fable 5.2, Opus 5.5, Sonnet 5.5 and Haiku 5.5 — took part on 17 and 18 December 2026, in three modes and 120 runs, about 18 million model tokens in all. The second day added Fable and Sonnet on the large instances, a contamination control and longer guided runs. A model's only tool is an oracle that prices schedules exactly and logs every call; the call log is audited against the agent's own tool count, and every prompt, call and schedule is kept in [`arena/runs/`](arena/runs/). Rules, caveats and how to reproduce: [`arena/README.md`](arena/README.md).

**Reference values** are the published 2015 best-knowns (`benchmark.json`), or this repository's record where lower (`NCOS_31` 9,420; `GPU_RUSH_60` 1,077, which has no published value). **Metaheuristics** are the six methods of the engine's race module — greedy, descent, tabu, tabu with diversification, the memetic AMA, and the Iterated Greedy (d = 2, accept-current, permutation pass) — each run 10 s on one core with seeds 1–3 (`engine/examples/race_trace.rs`); a metaheuristic cell is the median of the three seeds, "best of 6" the best method's median. **Models**: all four ran the seven instances up to 75 jobs; Opus, Fable and Sonnet also ran the seven larger ones (Haiku did not). One run per model and instance, two on `NCOS_41` and `NCOS_41a` (and for Opus on `STC_NCOS_41a`); a model cell is its best run. ★ below the reference, ✓ equal to it. Two oracle bugs surfaced on the second day and were fixed: totals of a million or more were printed rounded to six digits (only the two 500-job instances; every Opus and Fable run there stopped at the best-known value after its first submission), and a step with no feasible candidate made the next submission crash. The five Sonnet runs they touched were repeated on the fixed oracle; the originals are kept and marked in [`agents.json`](arena/results/agents.json).

### Direct: the model is the optimizer

The model proposes complete schedules — up to 8 per step, 10 steps — and gets back the exact cost of each and a per-job timeline of the step's best. It never sees a best-known value, and is told to use the whole budget unless it is certain it has reached the optimum.

| instance | n | best known | Iterated Greedy, 10 s | best of 6 metaheuristics, 10 s | Opus 5.5 | Fable 5.2 | Sonnet 5.5 | Haiku 5.5 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `NCOS_01` | 8 | 800 | 800 ✓ | 800 ✓ | 800 ✓ | 800 ✓ | 800 ✓ | 800 ✓ |
| `NCOS_11` | 20 | 2,022 | 2,022 ✓ | 2,022 ✓ | 2,022 ✓ | 2,022 ✓ | 2,022 ✓ | 2,022 ✓ |
| `NCOS_15` | 30 | 3,052 | 3,052 ✓ | 3,052 ✓ | 3,052 ✓ | 3,052 ✓ | 3,052 ✓ | 3,052 ✓ |
| `STC_NCOS_15` | 30 | 17,611 | 17,611 ✓ | 17,611 ✓ | 17,799 (+1.07%) | 17,799 (+1.07%) | 19,620 (+11.41%) | 17,884 (+1.55%) |
| `GPU_RUSH_60` | 60 | 1,077 | 1,096.5 (+1.81%) | 1,077 ✓ | 1,077 ✓ | 1,078.5 (+0.14%) | 1,247.5 (+15.83%) | 1,239.5 (+15.09%) |
| `NCOS_31` | 75 | 9,420 | 9,420 ✓ | 9,420 ✓ | 9,420 ✓ | 9,420 ✓ | 9,420 ✓ | 11,970 (+27.07%) |
| `STC_NCOS_31` | 75 | 6,615 | 6,615 ✓ | 6,615 ✓ | 6,615 ✓ | 6,615 ✓ | 6,615 ✓ | 6,615 ✓ |
| `NCOS_41` | 90 | 13,484 | 13,618 (+0.99%) | 13,618 (+0.99%) | 13,483 (-0.01%) ★ | 13,517 (+0.24%) | 13,493 (+0.07%) | – |
| `NCOS_41a` | 90 | 10,539 | 10,566 (+0.26%) | 10,548 (+0.09%) | 10,536 (-0.03%) ★ | 10,536 (-0.03%) ★ | 10,550 (+0.10%) | – |
| `STC_NCOS_41a` | 90 | 18,579 | 19,259 (+3.66%) | 18,648 (+0.37%) | 18,582 (+0.02%) | 18,580 (+0.01%) | 19,226 (+3.48%) | – |
| `STC_NCOS_51` | 200 | 139,675 | 202,585 (+45.04%) | 197,375 (+41.31%) | 139,675 ✓ | 139,675 ✓ | 139,675 ✓ | – |
| `STC_NCOS_51a` | 200 | 148,230 | 210,970 (+42.33%) | 179,760 (+21.27%) | 148,230 ✓ | 151,230 (+2.02%) | 151,230 (+2.02%) | – |
| `NCOS_61` | 500 | 1,269,365 | 1,269,365 ✓ | 1,269,365 ✓ | 1,269,365 ✓ | 1,269,365 ✓ | 1,386,668 (+9.24%) | – |
| `NCOS_61a` | 500 | 1,485,232 | 1,485,623 (+0.03%) | 1,485,232 ✓ | 1,485,232 ✓ | 1,485,232 ✓ | 1,485,232 ✓ | – |

**Up to 75 jobs, reasoning alone is mostly enough.** Opus matched the reference on 6 of the 7 small instances, Fable and Sonnet on 5, Haiku on 4 — often in the very first proposal, with a written argument for why the schedule could not be improved. **Above that size the picture turns.** On `STC_NCOS_51` and `STC_NCOS_51a` (200 jobs drawn from a few families of near-identical jobs) all six metaheuristics stall 21–50% above the best-known value at 10 s — only the adaptive ramp above closes that gap, in 90 s — while the models write it down: all three matched `STC_NCOS_51`, Opus and Fable in their first step; on `STC_NCOS_51a` Opus matched it, and Fable and Sonnet stopped at 151,230 (+2.0%) after one or two steps. On the 500-job `NCOS_61` and `NCOS_61a` the first schedule of Opus and Fable was the reference, derived by an exchange argument; Sonnet matched `NCOS_61a` and missed `NCOS_61` by 9%, ordering the jobs by weight over processing time and ignoring their due dates. On the 90-job instances Fable came within one unit of the published value on `STC_NCOS_41a` (18,580) and Sonnet ended `NCOS_41` at 13,493, below all three 600-second Iterated Greedy runs.

### Two new best-known values

Of the five instances the engine's own scorecard still lists as open, Opus beat the published value on two and matched it on two (`NCOS_61`, `NCOS_61a`):

| Instance | 2015 best known | Found by | Found | Gap | Iterated Greedy, 600 s, seeds 1–3 |
|---|---|---|---|---|---|
| `NCOS_41` | 13,484 | Opus 5.5, direct, step 3 of 10 (1 of 10 runs) | **13,483** | −0.01% | 13,530 · 13,524 · 13,518 (best +0.25%) |
| `NCOS_41a` | 10,539 | Opus 5.5, direct, first step; then Opus and Fable again, named and blind (5 of 10 runs) | **10,536** | −0.03% | 10,559 · 10,555 · 10,549 (best +0.09%) |

The margins are one and three units, but they are below anything published, so they cannot have been recalled, and they sit on instances where this engine has not reached the published value in any documented run: `ig solve <instance> --seconds 600 --seed <s>` ends 0.09–0.25% above it after about three billion evaluations per run. Both schedules are in [`arena/results/records.json`](arena/results/records.json); the Python reference and the Rust engine (`engine/examples/reprice.rs`) price them to the deci-unit, and CI re-prices them on every push. Iterated Greedy warm-started from each (`arena/polish.py`, 60 s × 3 seeds) found nothing cheaper. (The chart's grey lines are three further 600-second runs, of the race module's Iterated Greedy; they end at 13,519–13,529.)

The two records behave differently on a second look. **`NCOS_41a`'s 10,536 is the models' answer, not a lucky run:** six of the ten direct runs on it ended below the published 10,539 — five at 10,536, one at 10,537 — including three of the four runs with the instance disguised (next section). **`NCOS_41`'s 13,483 was found once:** the other nine runs ended at 13,493–13,940, seven of them within 25 units of where the 600-second Iterated Greedy ends (13,518–13,530).

**The fifth, `STC_NCOS_41a`, fell to the pair.** Opus's best schedule there is 18,582, 0.02% above the published 18,579. Handed to the Iterated Greedy as a starting point (`arena/polish.py`: the Python reference, d = 2, 60 s), it reached 18,579 exactly in two of three seeds, after 0.1 s and 1.4 s — on the instance where the engine alone ends 2.44% above the published value after 45 s × 3 seeds. It does so again from the second day's schedules: from Fable's 18,580 and from a second Opus run's 18,582 the same polish reached 18,579 in one seed of three each ([`polish.jsonl`](arena/results/polish.jsonl)). With that, every instance in the scorecard has now been matched or beaten by the engine, the model, or the two together.

![NCOS_41: best cost against time, Opus 5.5 versus the Iterated Greedy](docs/assets/arena-ncos41-clock.svg)

### Did the models remember? A contamination control

MaScLib has been public since 2015 and the CSVs sit in this public repository, so a model could in principle recognise an instance by its name and recall a published value or schedule. A value *below* anything published cannot be recalled, but matching the best-known value exactly — as the models did on the 200- and 500-job instances, often in one step — could be. So the seven instances above 75 jobs were run again **blind**: `oracle.py init --blind SEED` hands the model an isomorphic copy with job ids and family ids shuffled, the rows therefore in a random order, and no instance name (the run's folder name hides it too). Every schedule costs exactly what it costs on the original, so the scores compare one-to-one; the oracle maps the submitted ids back and logs both. Opus and Fable saw the same disguise; Opus's second runs on `NCOS_41`, `NCOS_41a` and `STC_NCOS_41a` a different one. Each cell lists every run.

| instance | n | best known | Opus, named | Opus, blind | Fable, named | Fable, blind | Sonnet, named | Sonnet, blind |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `NCOS_41` | 90 | 13,484 | 13,483 ★ · 13,515 | 13,530 · 13,508 | 13,517 · 13,520 | 13,519 | 13,493 · 13,765 | 13,940 |
| `NCOS_41a` | 90 | 10,539 | 10,537 ★ · 10,536 ★ | 10,536 ★ · 10,536 ★ | 10,536 ★ · 10,541 | 10,536 ★ | 10,550 · 10,555 | 10,564 |
| `STC_NCOS_41a` | 90 | 18,579 | 18,582 · 18,582 | 18,952 · 18,583 | 18,580 | 18,580 | 19,226 | 19,358 |
| `STC_NCOS_51` | 200 | 139,675 | 139,675 ✓ | 139,675 ✓ | 139,675 ✓ | 139,675 ✓ | 139,675 ✓ | 139,725 |
| `STC_NCOS_51a` | 200 | 148,230 | 148,230 ✓ | 148,230 ✓ | 151,230 | 148,230 ✓ | 151,230 | 148,230 ✓ |
| `NCOS_61` | 500 | 1,269,365 | 1,269,365 ✓ | 1,269,365 ✓ | 1,269,365 ✓ | 1,269,365 ✓ | 1,386,668 | 1,386,668 |
| `NCOS_61a` | 500 | 1,485,232 | 1,485,232 ✓ | 1,485,232 ✓ | 1,485,232 ✓ | 1,485,232 ✓ | 1,485,232 ✓ | 1,485,232 ✓ |

**Nothing points to recall.** Across the seven instances and three models, the blind best equals the named best in 12 of 21 cells and beats it in 2 (`STC_NCOS_51a` for Fable and Sonnet, which found 148,230 only blind). Of the seven cells where blind is worse, four are Sonnet's — whose runs scatter widely either way — and Opus's and Fable's three are one to twenty-five units. The exact matches survive the disguise: blind, Opus and Fable matched all four of the 200- and 500-job best-known values, every time in their first step, with the same written derivations (family blocks; an exchange argument for where the block of short jobs goes and how many long jobs to reject). And the `NCOS_41a` record came back blind in three of four runs. The control has a limit: the numbers themselves are unchanged, so a model that had memorised the file's values row by row could still, in principle, recognise it.

### The clock

The other side of the ledger. The table below sets the best value any model reached against the time the model took (agent wall-clock: thinking, tool calls and service latency) and the time the Iterated Greedy needs to reach the same value (median over seeds 1–3; Rust, one core; 600 s traces for `NCOS_41`, 10 s elsewhere).

| instance | LLM value | LLM wall-clock | Iterated Greedy reaches it in (median of 3) |
|---|---:|---:|---:|
| `NCOS_01` | 800 | 0.1 min | 3 µs |
| `NCOS_11` | 2,022 | 0.2 min | 346 µs |
| `NCOS_15` | 3,052 | 0.3 min | 436 µs |
| `STC_NCOS_15` | 17,799 | 2.8 min | 328 µs |
| `GPU_RUSH_60` | 1,077 | 26.2 min | not in 10 s (0/3 runs) |
| `NCOS_31` | 9,420 | 2.4 min | 1.4 s |
| `STC_NCOS_31` | 6,615 | 1.9 min | 20 ms |
| `NCOS_41` | 13,483 | 53.9 min | not in 600 s (0/3 runs) |
| `NCOS_41a` | 10,536 | 14.5 min | not in 10 s (0/3 runs) |
| `STC_NCOS_41a` | 18,580 | 19.2 min | not in 10 s (0/3 runs) |
| `STC_NCOS_51` | 139,675 | 2.3 min | not in 10 s (0/3 runs) |
| `STC_NCOS_51a` | 148,230 | 8.5 min | not in 10 s (0/3 runs) |
| `NCOS_61` | 1,269,365 | 0.8 min | 3.1 s |
| `NCOS_61a` | 1,485,232 | 1.0 min | not in 10 s (0/3 runs) |

On the small instances the Iterated Greedy reaches the model's value in microseconds to a second and a half, against minutes for the model — except `GPU_RUSH_60`, where its 10-second race configuration never reaches 1,077 (tabu with diversification and the AMA do). From 90 jobs up it is the other way round: on six of those seven instances the Iterated Greedy does not reach the model's value within its budget (the exception is `NCOS_61`, 3.1 s). The model's minutes buy something exactly where the local search stalls.

### Guided: the model steers the Iterated Greedy

Here the model replaces one thing — random destruction. Each of 25 iterations it picks which 1–8 scheduled jobs to remove; the engine repairs greedily exactly as `python/ig_scheduler.py` does and keeps the result as the current schedule, starting from the engine's own construction (seed 1). The baseline is the same loop with random destruction: 400 replicates from the same start for each d ∈ {2, 3, 4, 6, 8}, best d shown; the bracket gives its 10th–90th percentile range. In parentheses: the share of those runs that ended at or below the model's value.

| instance | random destruction, 25 iterations: median [10–90%] | Opus 5.5 | Fable 5.2 | Sonnet 5.5 | Haiku 5.5 |
|---|---:|---:|---:|---:|---:|
| `GPU_RUSH_60` | 1,308.5 [1,245.5–1,377.5], d=8 | 1,078.5 (0%) | 1,104 (0%) | 1,255 (14%) | 1,316.5 (57%) |
| `NCOS_31` | 9,920 [9,700–10,600], d=8 | 9,420 (0%) | 9,420 (0%) | 10,120 (74%) | 10,010 (65%) |
| `NCOS_41` | 16,237 [15,481–17,215], d=8 | 13,561 (0%) | – | – | – |
| `STC_NCOS_15` | 17,613 [17,611–17,671], d=3 | 17,611 (13%) | 17,611 (13%) | 17,611 (13%) | 17,635 (83%) |
| `STC_NCOS_31` | 7,865 [7,285–8,545], d=8 | 6,615 (0%) | 6,615 (0%) | 6,685 (0%) | 7,445 (23%) |
| `STC_NCOS_41a` | 20,328.5 [19,713–20,670], d=8 | 19,259 (0%) | – | – | – |

![GPU_RUSH_60: guided Iterated Greedy, model-chosen versus random destruction](docs/assets/arena-guided-gpu-rush-60.svg)

**Opus and Fable finish below every random run — all 2,000 of them, across the five values of d — on every instance but `STC_NCOS_15`,** where random destruction itself reaches the reference 13% of the time and the models tie with it. On `GPU_RUSH_60` and `NCOS_41`, Opus's 25 destructions also end below the Iterated Greedy's full 10-second result (1,078.5 vs. 1,096.5; 13,561 vs. 13,618), though each run took the model over half an hour. **Sonnet and Haiku land inside the random distribution.** Unlike the factory, where model capability bought nothing, choosing *which* jobs to destroy, one decision at a time with the schedule in view, rewards the stronger reasoner.

#### With 100 iterations

The same loop with a 100-iteration budget, on the two 90-job instances where Opus had run 25: Opus, Fable and Sonnet, the same start, against 400 random-destruction runs of 100 iterations for each d. In parentheses: the share of the best d's runs at or below the model's value.

| instance | budget used | random destruction, 100 iterations: median [10–90%], best of 400 | Opus 5.5 | Fable 5.2 | Sonnet 5.5 |
|---|---|---:|---:|---:|---:|
| `NCOS_41` | model's choice | 15,059 [14,554–15,781], 14,047, d=4 | 13,603 (0%) | 13,496 (0%) | 14,791 (26%) |
| `STC_NCOS_41a` | model's choice | 20,168 [19,266–20,206], 19,261, d=6 | 19,259 (0%, 17 it.) | 19,267 (12%, 18 it.) | 20,198 (86%, 17 it.) |
| `STC_NCOS_41a` | all 100 required | 20,168 [19,266–20,206], 19,261, d=6 | 19,259 (0%) | 19,259 (0%) | 20,164 (44%) |

![NCOS_41: guided Iterated Greedy over 100 iterations, model-chosen versus random destruction](docs/assets/arena-guided100-ncos41.svg)

**On `NCOS_41`, Opus and Fable again end below all 2,000 random runs** (best 13,816), and Fable's 100 destructions reach 13,496 — below all three 600-second Iterated Greedy runs (13,518–13,530), with about three billion evaluations each. More budget did not help Opus: its 25-iteration run had ended at 13,561. Sonnet stays inside the random distribution. **On `STC_NCOS_41a` all three models stopped by themselves after 17 or 18 iterations**, against the brief's "use the whole budget unless you are certain"; Fable said the oracle's replies were getting long. Rerun with one added sentence requiring all 100 submissions, Opus and Fable ended at 19,259 — the value at which Opus had stopped after 17 iterations, exactly the best of the 2,000 random runs, and the Iterated Greedy's own 10-second median. That value looks like a floor of the greedy repair itself: the published 18,579 lies below it, and only a schedule from outside the loop — the direct mode's, then polished — reaches it.

### Codegen: the model writes a solver

Each model wrote two single-file Python solvers (standard library only) without running them — no test, no feedback. Each solver then ran 10 s on one core with seeds 1–3 (cell: median), against the Python Iterated Greedy under the same budget.

| instance | Iterated Greedy (Python), 10 s | Opus 1 | Opus 2 | Fable 1 | Fable 2 | Sonnet 1 | Sonnet 2 | Haiku 1 | Haiku 2 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `NCOS_01` | 800 | 800 | 800 | 800 | 800 | 800 | 800 | 800 | 800 |
| `NCOS_11` | 2,022 | 2,022 | 2,022 | 2,022 | 2,022 | 2,022 | 2,022 | 2,022 | 2,022 |
| `NCOS_15` | 3,052 | 3,052 | 3,052 | 3,052 | 3,052 | 3,052 | 3,052 | 3,052 | 3,052 |
| `STC_NCOS_15` | 17,611 | 17,611 | 17,611 | 17,611 | 17,611 | 17,611 | 17,647 | 17,611 | 17,659 |
| `GPU_RUSH_60` | 1,172.5 | 1,077 | 1,077 | 1,077 | 1,077 | 1,077 | 1,077 | 1,215.5 | 1,200.5 |
| `NCOS_31` | 9,480 | 9,440 | 9,420 | 9,510 | 9,490 | 9,420 | 9,490 | 9,540 | 9,590 |
| `STC_NCOS_31` | 6,615 | 6,615 | 6,865 | 6,865 | 6,865 | 6,865 | 6,865 | 6,865 | 6,865 |
| lines of code | – | 769 | 449 | 523 | 388 | 168 | 249 | 123 | 126 |

All eight solvers ran first time and every schedule they returned was valid. Six are simulated annealing; both Opus solvers reinvented destroy-and-repair — the Iterated Greedy's own idea — with annealing acceptance. On `GPU_RUSH_60` six of eight reach the record 1,077, where the Python Iterated Greedy's median is 1,172.5. On `STC_NCOS_31` seven of eight stop at 6,865 (+3.8%), where the Iterated Greedy reaches the reference. Opus's first solver matched or beat the Python Iterated Greedy on all seven instances; the other seven trade wins and losses with it.

**Verdict.** As a raw optimizer a frontier model is slow but surprisingly strong: it reads structure — family blocks, deadline crunches, identical jobs — that a local search has to stumble into, and on two instances that structure was worth a new best-known value. Disguising the instances changed nothing that matters, so this is reasoning, not memory. The best results came from the pair: the model's schedule as the starting point, the metaheuristic for the last few units. As a guide inside a metaheuristic it beats random destruction outright when the model is strong enough. As a solver author it writes working, competitive code blind — and at its best rediscovers the Iterated Greedy. The cheapest reliable optimizer remains the metaheuristic; the most interesting use of the model is where the metaheuristic stalls.
