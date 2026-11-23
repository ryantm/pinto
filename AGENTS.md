# Pinto agent instructions

Pinto is an independently implemented Rust plain-text double-entry ledger engine,
agent interface, and live web application. The project's own work is CC0-1.0.

## Cleanroom boundary

- Implement from first principles using public user-facing format documentation
  and independently written specifications. Record reference URLs in
  `docs/compatibility.md` when adding behavior.
- Do not read, copy, translate, vendor, or derive implementation code, grammars,
  tests, fixtures, or internal architecture from Beancount or other ledger engines.
- Public syntax and externally observable behavior are compatibility targets;
  independently invent all examples and tests. Do not describe this workflow as
  a formally separated two-team cleanroom process.
- Respect dependency licenses. CC0 applies to Pinto's original contributions,
  not to third-party dependencies.

## Private data

- Treat any user-supplied ledger as private, read-only reference material. Never edit it for
  this project. Its values must never enter this repository, Git history,
  fixtures, snapshots, screenshots, logs, issue/PR text, or external services.
- Inspect structure through local aggregation that emits only counts and feature
  categories. Do not print raw ledger lines, account names, payees, dates,
  amounts, filenames below that root, metadata, or document contents.
- Private smoke tests must emit only aggregate success/failure and diagnostic
  codes/counts, never diagnostic messages, source spans, or serialized ledgers.
- Fixtures must be entirely invented, including account names, amounts, dates,
  and descriptions. Do not sanitize private records into fixtures.
- Keep loaded data in memory. Do not add analytics, telemetry, remote assets,
  automatic uploads, or ledger caches to the source tree.
- Publish only independently invented fixtures and measurements obtained from them.
  Keep all private-ledger counts, timings, comparison results and local paths out
  of source, docs, Git history, CI logs and artifacts.

## Product contract

- Target all documented Beancount ledger text features. Track syntax acceptance
  separately from accounting semantics and extension execution.
- Do not silently ignore unsupported behavior. Produce structured diagnostics
  and keep `docs/compatibility.md` and `todo.md` honest about gaps.
- Use decimal arithmetic, deterministic output, source locations, and stable
  diagnostic codes. Never use binary floats for accounting calculations.
- Show financial report amounts in full currency units with parentheses for
  negatives. Do not scale amounts into thousands or millions. Misc grouping
  changes row visibility, not the units or underlying account values.
- Prefer JSON interfaces with explicit schemas, IDs, filters, pagination,
  capabilities, and predictable exit codes for LLM/tool callers.
- Use native Topcoat routes and layers for the Rust web server. Preserve HTTP
  JSON contracts, Host/Origin checks on all routes/methods, bounded validation,
  and SSE revision updates. Use `nix develop` for the Rust 1.98+ toolchain.
- Bind loopback by default, and update the UI for
  edits, deletions, renames, and newly matched include files. Do not execute
  ledger-configured plugins or queries as arbitrary code.
- Preserve invalid entries and expose diagnostics where possible. Never present
  an incomplete/erroring ledger as successfully validated.

## Workflow

- Maintain `todo.md` with `[ ]` and `[x]`; update it with every substantive change.
  Mark tasks finished only when implemented and verified. Keep follow-up gaps
  explicit rather than claiming complete compatibility prematurely.
- Run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and
  `cargo test` before committing. Add meaningful synthetic regression tests for
  accounting, parsing, loader, and live-update behavior.
- Keep this directory an independent Git repository. Do not stage ancestor-repo
  changes. GitHub repository must remain **private** until the owner requests a
  visibility change. Never commit credentials or private ledger content.
- Do not spawn sub-agents unless the owner explicitly requests parallel agents.
- Reports and CLI need not clone Beancount. Design them for Pinto's users and
  agent callers, with documented behavior and limitations.

## Authorized local differential testing

The owner authorizes comparing Pinto and Beancount outputs and benchmarking both
on the private ledger. Treat Beancount solely as an executable reference: public
CLI/library calls and output comparisons are allowed; implementation/source
inspection is not. Disable reference caches and never write to private inputs.
Keep values only in process memory, catch failures without dumping inputs, and
emit aggregate counts, mismatch categories, versions, and timing distributions.
Never upload raw comparisons. Use `scripts/compare.py` for reproducible checks.

## Documentation publishing

Use `ryantm/mmdoc-action@v1`, following the agenix documentation workflow, with
`docs/toc.md`. Build HTML artifacts in CI. Keep Pages
deployment conditional on the `PAGES_ENABLED` repository variable. Only the
owner may authorize publishing or a repository visibility change.
