# Performance and conformance {#benchmarks}

Use the invented demo to measure local ledger loading and report generation.

```sh
cargo build --release --locked
target/release/pinto benchmark fixtures/demo/main.beancount --iterations 7
```

The benchmark reports parsing and accounting times, full loads with cached
parses, and polls of unchanged inputs. It warms the operating system file cache
before timing. To compare results with Beancount, run the commands below in the
comparison shell.

```sh
nix develop .#comparison
python scripts/compare.py fixtures/demo/main.beancount --runs 7
```

An optional `--baseline /path/to/earlier/pinto` argument compares the two Pinto
exports and measures both binaries. The reference engine runs with its application
cache disabled. The comparison checks transaction coverage, posting units and
costs, metadata, document coverage and final balances.

For multi-file scale and memory (peak RSS) measurements on entirely invented
synthetic ledgers (10k–50k transactions covering FIFO/AVERAGE lots, currency
conversions, and full/balance-only reports), run:

```sh
python3 scripts/synth-bench.py --pinto ./target/release/pinto --tx 50000 --runs 3
```

For browser measurements, start the demo server and headless Chromium as
described in the [development guide](#development). Run
`node scripts/browser-smoke.mjs --measure-load` to measure the time to display
the balance sheet, encoded response bytes and number of report requests under
emulated mobile conditions. Publish measurements only for invented fixtures.
