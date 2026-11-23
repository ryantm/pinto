# Getting started {#getting-started}

Install Rust 1.98 or newer and a C linker, then build:

```sh
cargo build --release --locked
./target/release/pinto check fixtures/demo/main.beancount
./target/release/pinto serve fixtures/demo/main.beancount
```

Open `http://127.0.0.1:3000`. The demo uses entirely invented transactions for
Juniper Studio. The home page shows its balance sheet. For the demo's historical
charts, choose an as-of date of `2025-09-30` and a range starting `2025-01-01`.
Net worth and Income & loss support monthly and quarterly periods.
Edit a file under `fixtures/demo/entries/` or create another
`.beancount` file there to see a live update. Validation failures also update the
page; old successful balances are never silently presented as current.

On Nix systems:

```sh
nix develop
cargo run -- serve fixtures/demo/main.beancount
# Or build and run the packaged release:
nix build
nix run . -- serve fixtures/demo/main.beancount
```

Use your own ledger by passing its root file to `check`, `serve`, `export`, or
`agent`. Include paths resolve relative to the file declaring them. Inputs are
read-only: Pinto never edits or writes a cache next to them.

```sh
pinto check /path/to/ledger.beancount --json
pinto export /path/to/ledger.beancount
pinto entries /path/to/ledger.beancount --account Assets --limit 20
pinto balances /path/to/ledger.beancount --account Assets
```

`check` and `validate` exit 0 for valid books and 1 for ledger errors; usage and
process errors exit 2. Export and query commands return their validation status
in JSON and do not fail merely because the ledger contains diagnostics.

For a private aggregate-only check, use `check --summary-only`. This prints
counts and diagnostic codes without paths, amounts, or account names.

The web server binds loopback by default. `--bind` accepts another socket address
and `--poll-ms` controls the refresh interval (default 500 ms, minimum 100 ms).
Use repeatable `--allow-host HOSTNAME` arguments for additional trusted HTTP Host
names, without ports. The bound IP address and loopback names are already allowed.
The server has no login system: use a trusted authenticated reverse proxy before
exposing it beyond your machine. Its Host and Origin checks reject cross-origin
requests. No API changes ledger files.
