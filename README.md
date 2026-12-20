# Pinto

**Own your financial history forever—in plain text files on your own computer,
with a fast, book-like live web dashboard.**

Pinto is an independent Rust plain-text double-entry ledger engine, live web
application, and structured JSON agent interface that reads Beancount-format
files. Original work is **CC0-1.0**.

👉 **Read the documentation:** https://ryantm.github.io/pinto/

- New to plain-text accounting? Read [Plain-text accounting basics](https://ryantm.github.io/pinto/accounting-basics/)
- Want templates to copy? See [Personal & company finance examples](https://ryantm.github.io/pinto/guides/)

## Why track finances in plain text?

- **You own your data permanently**: Readable in any text editor decades from
  now, offline, easy to back up, and versionable with Git—no subscriptions or
  vendor lock-in.
- **Math you can trust**: Double-entry bookkeeping and bank-statement `balance`
  assertions catch typos, duplicates, and missing charges automatically.
- **Private by design**: Runs locally on your machine with zero telemetry, no
  remote assets, and read-only access to your ledger files.
- **Live web book + AI-ready CLI**: Edit a file and watch your Balance Sheet,
  Net Worth, Profit & Loss, and Journal update automatically—or query and
  validate drafts with `pinto agent` using exact decimal arithmetic.

## Quick start

```sh
cargo build --release --locked
./target/release/pinto check fixtures/demo/main.beancount
./target/release/pinto serve fixtures/demo/main.beancount
```

Open **http://127.0.0.1:3000** to explore the invented Juniper Studio demo.
Edit any file under `fixtures/demo/entries/` to watch the browser update live.

```sh
pinto entries ledger.beancount --account Assets --limit 20
pinto balances ledger.beancount --account Assets
pinto agent ledger.beancount
# stdin: {"id":1,"method":"summary"}
```

## Documentation

- [Welcome to Pinto](docs/introduction.md)
- [Plain-text accounting basics](docs/accounting-basics.md)
- [Personal & company finance examples](docs/guides.md)
- [Getting started](docs/getting-started.md)
- [Financial reports and valuation rules](docs/reports.md)
- [Ledger compatibility](docs/compatibility.md)
- [Agent and HTTP reference](docs/interfaces.md)
- [Architecture](docs/architecture.md)
- [Formal verification](docs/formal-verification.md)
- [Performance and conformance](docs/benchmarks.md)
- [Development and publishing](docs/development.md)
- [Cleanroom provenance](docs/provenance.md)
- [Task tracker](todo.md)

The [compatibility guide](docs/compatibility.md) distinguishes implemented
behavior from remaining conformance work and extension boundaries. Python
plugins and Beancount SQL are preserved as declarations but not executed.

## Development & verification

Rust 1.98+ is required. Use `nix develop` for the Rust toolchain, `nix develop .#verification`
for Lean 4 and TLA+ tools (`./scripts/verify-formal.sh`), and `nix develop .#comparison`
for authorized local black-box comparison against Beancount (`scripts/compare.py`).

```sh
cargo fmt --all --check
cargo clippy --workspace --locked --all-targets -- -D warnings
cargo test --workspace --locked
```
