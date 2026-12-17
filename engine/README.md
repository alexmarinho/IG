# engine — the Rust core

The validated solver: the MaScLib parser, the incremental evaluator (an edit re-times only the jobs after it and stops at the first idle gap that absorbs the change), the Iterated Greedy, and the five other methods the pages race against it. (The dynamic deadline d̄ⱼ of the 2015 study is documented in ../docs/algorithm.md and implemented in ../legacy/ig.py; this engine does not need to compute it, because `State::best_insertion`'s strict improvement test makes the same accept-or-reject decision at every position.) Money is kept in integer tenths of a data unit (the data has 0.1-granular tardiness weights); reported costs are in data units.

```bash
cargo run --release -- solve <instance.csv> [--seconds 5] [--d 2] [--dmax 0] [--accept current|best] [--no-permute] [--seed 1] [--target COST]
cargo run --release -- validate <masclib_dir> <benchmark.json> [--seconds 2] [--runs 1] [--d 2] [--dmax 0] [--accept current|best] [--no-permute] [--seed 1]
cargo test --release   # evaluator vs a brute-force oracle, fixed-seed pins, Python cross-check, best-known regression, the CLI
```

WebAssembly build (powers the [live demo](https://alexmarinho.github.io/IG/); about 114 KB, plain C-ABI exports, no wasm-bindgen):

```bash
rustup target add wasm32-unknown-unknown
RUSTFLAGS="-C panic=abort" cargo build --release --target wasm32-unknown-unknown --no-default-features
```

On every push to `master` the `deploy-studio` workflow rebuilds it and publishes it to the Studio and the homepage.

Library surface for custom heuristics: `Instance` (the parser), `State` (one solution and its incremental pricers: `try_insert`, `try_replace`, `try_remove_within`, `try_reposition_within`, and the edits that apply them), `ops` (the moves and the greedy and swap passes every method shares), `Run` (the step-by-step Iterated Greedy that the CLI and the WebAssembly exports both drive) and `race` (six methods on one instance under one budget of evaluations). How it is verified and what it found: [`../RESULTS.md`](../RESULTS.md).
