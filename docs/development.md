# Development and publishing {#development}

Read `AGENTS.md` before contributing. `todo.md` tracks finished and outstanding
work. All test data must be independently invented. The private ledger is not a
fixture and must never enter commits, logs, screenshots, or CI.

```sh
cargo fmt --all --check
cargo clippy --workspace --locked --all-targets -- -D warnings
cargo test --workspace --locked
cargo run -- check fixtures/demo/main.beancount
node --test scripts/statement.test.mjs
node scripts/server-smoke.mjs
```

Rust 1.98 or newer is required by Topcoat 0.9. Use `nix develop` for the
pinned compatible Rust compiler, formatting/lint tools, and linker.
`nix develop .#verification` supplies Lean 4, CaDiCaL, Z3, and JDK 21 for
running `./scripts/verify-formal.sh` (see the [formal verification guide](#formal-verification)).
`nix develop .#comparison` additionally supplies a Python environment with
Beancount for authorized local black-box comparisons. These verification and
reference dependencies are never linked to Pinto or distributed with the binary.

`server-smoke.mjs` starts the built binary on an ephemeral loopback port with its
own invented temporary ledger. It verifies HTTP HEAD responses, SSE over a real
connection, file creation/edit/rename/deletion, error recovery, and bounded
SIGTERM shutdown with an open event stream. It accepts an optional binary path
for checking a Nix package; it never accepts an existing ledger path.

## Browser checks

`scripts/browser-smoke.mjs` drives Chromium through its DevTools protocol using
Node 24, with no frontend dependencies. Run it only against the invented demo.
It checks the default balance sheet, net worth chart, monthly/quarterly views,
losses, account drill-down, accounting negatives, full currency amounts, Misc
disclosure, adjacent monthly/quarterly columns, period-specific journal links,
partial periods, and the fixed account column on mobile. The Node statement tests exercise grouping caps,
missing prices, offsetting balances, parent totals, changing account hierarchies
across periods, and decimal precision. Screenshots
go to ignored `target/` paths; never point this script at a private ledger.

Start the demo and a headless browser in separate terminals, then run the check:

```sh
cargo run -- serve fixtures/demo/main.beancount --bind 127.0.0.1:3017
chromium --headless --disable-gpu --remote-debugging-port=9227 \
  --user-data-dir=/tmp/pinto-browser-review about:blank
node scripts/browser-smoke.mjs
```

## mmdoc and GitHub Pages

Documentation lives in `docs/`; `docs/toc.md` defines the site navigation.
`.github/workflows/docs.yml` uses `ryantm/mmdoc-action@v1`, following the agenix
workflow pattern. Pull requests and pushes build single-page and multi-page
HTML and upload a `pinto-documentation` artifact.

Pages deployment requires the `PAGES_ENABLED` repository variable (`true`),
GitHub Pages configured with **GitHub Actions** as the build source, and an
explicit decision to publish. Documentation and CI artifacts may contain only
invented examples and measurements from those examples.

## License

Pinto's original code, fixtures, and documentation are CC0-1.0. The complete
legal text is in `LICENSE`. Dependency licenses remain their own; the public
domain dedication does not relicense third-party code.
