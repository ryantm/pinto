# Architecture {#architecture}

Pinto is a Rust library and binary, with a Topcoat 0.9 server and a small embedded
browser client. No Node build, database, or frontend package installation is
needed. The browser uses native Server-Sent Events and JSON endpoints.

Topcoat owns routing, application context, request layers, bounded body extraction,
JSON responses, SSE, and the HTTP server. Its router negotiates gzip or Brotli for
responses of at least 1 KiB and keeps the SSE stream uncompressed. Embedded
HTML/CSS and the browser client keep the accounting document presentation and
exact decimal formatting. No Topcoat browser
runtime, asset build pipeline, cookies, or sessions are configured.

A pathless Topcoat layer checks Host and Origin on every route and method,
including failures, and adds no-store and content-security headers. It replaces
Topcoat's default Origin policy with Pinto's stricter all-method check and JSON
error envelope. Validation retains its 1 MiB body limit and 400/413/415/422 status
semantics; URL-encoded filters retain their existing empty/duplicate/unknown-field
behavior. SIGINT and SIGTERM stop new connections and allow five seconds for
in-flight requests before closing persistent SSE streams.

Framework reference: [Topcoat routing and serving guide](https://github.com/tokio-rs/topcoat/blob/v0.9.0/crates/topcoat/docs/router.md).
Topcoat is MIT-licensed; Pinto's original work remains CC0.

| Module | Responsibility |
| --- | --- |
| `pinto-decimal` | 16-byte strict-provenance `Decimal` (`Option<Decimal> == 16 B`), `i64`/`u64` fast paths, 28-digit half-even division, `BigDecimal` overflow fallback |
| `model` | Directives, interned `SharedStr`, metadata, postings, diagnostics, snapshots |
| `syntax` | UTF-8 tokenization, single-pass decimal lexing, expressions, source locations, directive parsing |
| `loader` | Local file graph, parallel recursive glob includes, documents, content revision |
| `engine` | Account validation, indexed `AccountLots` + undo-logged atomic staging, interpolation, assertions, padding, date-checkpointed `EvalCache` |
| `api` | Filters, pagination, JSON agent dispatch, summary and balance views |
| `reports` | Historical prices, indexed balance sheet, net worth, cached monthly and quarterly income |
| `web` | HTTP routes, live snapshots, SSE, RFC 3986 Host/Origin and security headers |

The loader rereads the graph and re-expands includes at every polling interval.
A content digest includes source paths, contents, discovered document paths,
and read errors. The web server and JSON-line agent retain parsed files in memory,
keyed by a SHA-256 digest of their contents. Unchanged revisions skip syntax-tree
assembly and accounting evaluation. The web server also keeps a date-checkpointed `EvalCache` in memory so reloads
that modify recent entries reuse verified historical checkpoints when
configuration, declared accounts, and clean prefixes match. Removed files leave
the cache. Every scan rehashes contents and repeats include/document discovery,
including when file sizes and modification times are unchanged. A shared pool of
workers lists document directories and reads/parses included files concurrently.
Results are consumed in sorted depth-first order so traversal timing cannot
change the revision or entry ordering. No cache is written to disk.

A new snapshot is built off the HTTP worker threads, then swapped atomically.
Readers can finish against their previous immutable snapshot. SSE transmits the
revision rather than the ledger, and the browser fetches a bounded view. A
reload with syntax or accounting errors publishes its diagnostics and invalid
status just like any other change.

Transactions stage only the accounts they can change, including a configured
rounding account. Successful booking and balance
checks commit all postings together. Failure retains the source entry with an
error and commits none of its inventory changes. Other entries continue loading.
A first accounting pass plans padding; generated transactions are dated at the
pad directive, then a final pass checks the resulting chronological ledger.

The engine preserves arbitrary-precision decimal literals. Division, valuation
weights, residual sums, and inventory accumulation use 28 significant digits
with half-even rounding. Inferred
unit values use currency tolerances when a precision is available. Binary
floating point is used only for elapsed-time measurements.

Resource limits: 64 include levels, 10,000 source files, 64 MiB per source file,
256 MiB across source text, 128 expression levels, 4,096 digits per literal, and
32 document-directory levels. Document discovery does not read document content
or traverse directory symlinks. Include files may be outside the root directory,
as required for existing local ledgers; HTTP text validation cannot do so.
