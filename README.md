# Pinto

An independent Rust ledger engine, agent interface, and live web application for
Beancount-format plain-text books. Original work is **CC0-1.0**.

```sh
cargo build --release --locked
./target/release/pinto check fixtures/demo/main.beancount
./target/release/pinto serve fixtures/demo/main.beancount
```

Open **http://127.0.0.1:3000**. Edits, newly included files, renames, and deletions
update the balance sheet, net worth history, monthly/quarterly income reports,
journal, and diagnostics automatically. The server
and ledger engine are Rust; a small embedded browser client needs no build step.
The demo is entirely invented.

Pinto supports the documented directive families, decimal expressions, typed
metadata, recursive includes, cost lots and booking, prices, interpolation,
balance assertions, and padding. Its JSON CLI, HTTP API, and JSON-line agent
protocol share one engine. A snapshot explicitly reports whether it is valid.

```sh
pinto entries ledger.beancount --account Assets --limit 20
pinto balances ledger.beancount --account Assets
pinto agent ledger.beancount
# stdin: {"id":1,"method":"summary"}
```

The [compatibility guide](docs/compatibility.md) distinguishes implemented
behavior from remaining conformance work and extension boundaries. Python
plugins and Beancount SQL are preserved as declarations but not executed.
This is an independent implementation, not a certification of complete parity.
See the [provenance record](docs/provenance.md) for the cleanroom research process
and its limits.

Documentation is built with **ryantm/mmdoc-action**, following the agenix pattern.
Download the `pinto-documentation` artifact from the Documentation workflow.
GitHub Pages deployment is controlled by the `PAGES_ENABLED` repository variable.

- [Getting started](docs/getting-started.md)
- [Financial reports and valuation rules](docs/reports.md)
- [Agent and HTTP reference](docs/interfaces.md)
- [Architecture](docs/architecture.md)
- [Formal verification](docs/formal-verification.md)
- [Conformance and benchmarks](docs/benchmarks.md)
- [Development and publishing](docs/development.md)
- [Task tracker](todo.md)
- [Agent rules](AGENTS.md)

Rust 1.98+ is required. For Nix development, use `nix develop`; for Lean 4 /
TLA+ formal verification tools, use `nix develop .#verification` and
`./scripts/verify-formal.sh`; for authorized local comparison with Beancount,
use `nix develop .#comparison`. Private ledgers stay outside this repository.
`scripts/compare.py` emits only aggregate comparisons and timing statistics and
disables Beancount's cache.

```sh
cargo fmt --all --check
cargo clippy --workspace --locked --all-targets -- -D warnings
cargo test --workspace --locked
```
