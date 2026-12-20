# Formal verification and optimization plan {#formal-verification}

This document defines Pinto's formal verification strategy for simultaneously
**confirming accounting correctness**, **enabling aggressive speed optimizations**,
and **reducing memory usage**. Every verification layer and optimization target is
grounded in Pinto's current codebase (~8.2k lines of Rust across 11 source files,
containing a single `unsafe` call at `src/decimal.rs:348`) and respects Pinto's
cleanroom, CC0-1.0, and private-data rules in `AGENTS.md`.

## 1. Core thesis: verification as an optimization enabler

Conventional software engineering treats formal verification and performance
engineering as opposing forces: proofs feel slow to maintain, while fast paths,
bit-packed representations, and incremental caches are notorious sources of
subtle bugs. In a double-entry ledger engine, the relationship is the reverse:

- **Fast paths drift without machine-checked equivalence.** During Pinto's first
  formal verification pass (Specular TLA+/TLC), fixing total-cost ULP rounding
  (`D-1`) and same-currency pricing (`D-2`) in the general `transaction()` solver
  initially left `transaction_uncosted()` and `transaction_uncosted_in_place()`
  out of sync until regression tests caught the divergence. Symbolic equivalence
  checking eliminates this entire class of regression.
- **Compact memory layouts require proof of isomorphism.** Moving from heap-heavy
  reference-counted strings and per-transaction `Vec<Posting>` allocations to
  dense integer IDs (`AcctId`, `CurId`, `FileId`), flat arena pools, and 16-byte
  `Copy` decimals cuts RSS and cache misses dramatically—provided index bounds,
  bijective interning, deterministic ordering, and exact arithmetic equivalence
  are formally proved.
- **Incremental evaluation requires proof of invalidation soundness.** Avoiding
  full-ledger re-evaluation on every edit or poll is safe only when the exact
  conditions that invalidate earlier dates (`option`, `open`, `close`, `pad`,
  `price`, lot-cost mutations) are modeled and checked against concurrent file
  changes and SSE publication.

### Evidence from Pinto's Phase 0 verification baseline

An initial Specular TLA+/TLC verification pass over `src/engine.rs`,
`src/reports.rs`, and `src/decimal.rs` confirmed **11 real defects (`D-1`–`D-11`)**—including
a single-currency conservation violation (`5 USD @ 2 USD`), repeating-division
1-ULP loss (`3 ORB {{10 USD}}`), `AVERAGE` booking phantom lots in report replay,
chained-pad Pass 2 failures, self-pad transaction generation, and an unexpected
costed-vs-uncosted mixed-sign booking bug (`D-11`) discovered automatically by
TLC during convergence checking. After fixing all 11 defects, post-fix TLC
exhaustively verified **20.3 million states (5.64 million distinct states)** and
validated 6 synthetic Pinto execution traces with **0 invariant violations**.

This plan scales that proven workflow across the entire stack—from bit-level
decimal arithmetic up to concurrent live reloading and unbounded mathematical
theorems.

## 2. Current codebase baseline and bottleneck anatomy

### Source footprint and trust boundary

| Module | LOC | Role | Primary verification risk |
| --- | ---: | --- | --- |
| `src/engine.rs` | 2,389 | Account lifecycle, booking, interpolation, padding, balance checks | Accounting soundness, fast-path drift, multi-pass convergence |
| `src/decimal.rs` | 1,247 | Inline `i128` + `BigDecimal` overflow decimal arithmetic (1 `unsafe`) | Overflow, scale mismatch, half-even rounding, UTF-8 `unsafe` |
| `src/loader.rs` | 836 | Parallel glob/include graph, parse cache, speculative doc discovery | Cache staleness, nondeterministic ordering, symlink/cycle limits |
| `src/model.rs` | 774 | Core AST, `SharedStr`, `Interner`, `Snapshot`, `Position`, `Posting` | Memory footprint, per-entry heap overhead, serialization stability |
| `src/syntax.rs` | 727 | Recursive-descent parser, expressions, metadata/tag stacks | Panic-freedom, recovery soundness, expression depth limits |
| `src/reports.rs` | 654 | Historical FX graph (`Rates`), balance sheet, P&L, `balance_only` | `full` vs `balance_only` parity, zero-price/cycle handling |
| `src/web.rs` | 544 | Topcoat 0.9 routes, Host/Origin layer, uploads, SSE live reload | CSRF/Host bypass, path traversal, stale SSE revisions |
| `src/syntax/lex.rs` | 410 | Byte-streaming UTF-8 tokenizer | Slice bounds, UTF-8 boundary handling, escape/number parsing |
| `src/api.rs` | 382 | Filtering, pagination, streaming JSON-line agent protocol | Filter/pagination bounds, schema determinism |
| `src/main.rs` | 256 | CLI dispatch and synthetic benchmark runner | Exit-code and CLI contract consistency |

Total Rust source: **8,227 lines**, with **exactly one `unsafe` block**
(`src/decimal.rs:348`, converting an internal ASCII digit buffer via
`std::str::from_utf8_unchecked`).

### Measured in-memory struct sizes (`x86_64`)

Measured directly from `std::mem::size_of::<T>()` on the current codebase:

| Type | Current size | Target size | Main bloat drivers |
| --- | ---: | ---: | --- |
| `Decimal` / `Option<Decimal>` | 24 B (non-`Copy`) | 16 B (`Copy` inline) | `i128` + `i32` scale + enum tag; `Box<BigDecimal>` prevents `Copy` |
| `SharedStr` | 16 B | 4 B (`AcctId`/`FileId`) / 2 B (`CurId`) | Fat `Arc<str>` pointer + atomic refcount traffic on clone/drop |
| `Source` | 24 B | 8–12 B | 16 B `SharedStr` filename duplicated on every entry and posting |
| `Amount` / `AmountSpec` | 40 B | 20–24 B | 24 B `Decimal` + 16 B `SharedStr` currency |
| `Posting` | 112 B + `Vec` heap alloc | 32–40 B (flat arena) | 24 B `Source`, 16 B `account`, 40 B `units`, 24 B rare `Option<Box<_>>` pointers |
| `Directive` | 72 B | 32–40 B | Inline `Vec<Posting>` (24 B) + `SharedStr` fields + wide variants |
| `Entry` | 152 B | 56–64 B (1 cache line) | 24 B `EntryId` + 24 B `Source` + 72 B `Directive` + 24 B metadata/tags |
| `Position` | 64 B | 28–32 B | 16 B `account` + 40 B `Amount` + 8 B `Option<Box<Cost>>` |

### Measured synthetic baseline (`fixtures/demo/main.beancount`)

On the independently invented 4-file, 66-entry demo fixture
(`target/release/pinto benchmark fixtures/demo/main.beancount --iterations 7`):

- Median cold read + parse + accounting: **0.33 ms** (`read_parse` ~0.16 ms,
  `accounting` ~0.09 ms).
- Median `unchanged_poll`: **0.10 ms** (dominated at scale by rehashing every
  file and re-walking document directories even when nothing changed).

On larger multi-year ledgers, the three dominant cost centers are:

1. **Polling & I/O overhead**: full SHA-256 rehashing and recursive document
   directory walks on every poll interval.
2. **Heap allocation & cache footprint**: `Posting` (112 B) and `Entry` (152 B)
   allocated across thousands of separate `Vec<Posting>` buffers, plus string
   hashing in `HashMap<SharedStr, ...>` across engine and reports.
3. **Full-graph recomputation**: editing a single recent transaction re-sorts and
   re-evaluates the entire historical ledger from the earliest date.

## 3. State-of-the-art layered verification architecture

No single formal method covers bit-level arithmetic, unbounded data-structure
invariants, algebraic accounting theorems, and concurrent file/SSE protocols
equally well. Pinto's plan uses **five complementary, state-of-the-art layers**
where each tool owns the exact obligation class it discharges best:

| Layer | Tooling (2025–2026 SOTA) | Proof paradigm | What it proves for Pinto |
| --- | --- | --- | --- |
| **L1. Bit-precise & contract checking** | **Kani** (`-Zfunction-contracts`, `stub_verified`, loop contracts) + **Bolero** | Symbolic SAT/SMT over real Rust MIR (CBMC/CaDiCaL) | Zero panics/overflows in `Decimal` & `lex`, `unsafe` soundness, exact fast-path equivalence (`fast ≡ general`), HTTP/upload security checks |
| **L2. Deductive systems verification** | **Verus** (SMT/Z3 with ghost state & linear permissions) | Deductive verification embedded in Rust | Unbounded index/arena safety for dense `AcctId`/`CurId`/`PostingPool`, bijective interner, inductive lot-booking & `replay_position` invariants with zero runtime overhead |
| **L3. Algebraic & refinement proofs** | **Charon + Aeneas → Lean 4** (with `bv_decide` & Mathlib) | Pure functional extraction + machine-checked interactive proof | Unbounded theorems: Global Double-Entry Conservation, Cost-Basis Conservation, `DenseEngine` refinement of `StringEngine`, incremental-vs-full evaluation equivalence |
| **L4. State-machine & concurrency checking** | **TLA+ (`TLC` + `Apalache` symbolic SMT + Specular trace validation)** | Explicit BFS + symbolic SMT + real-trace conformance | Multi-pass chained padding, `loader::Cache` + speculative doc discovery, event-driven watcher + SSE revision monotonicity, checkpoint invalidation soundness |
| **L5. UB, simulation & differential testing** | **Miri** + **Bolero/libFuzzer** + **DST** + **`scripts/compare.py`** | Dynamic UB detection, coverage-guided fuzzing, deterministic simulation, black-box oracle | Zero UB on all `unsafe` paths, parser fuzz resilience, filesystem-race DST, cleanroom differential checks against executable Beancount |

### Why this workspace architecture avoids toolchain drift

Pinto's web server uses Topcoat 0.9, which requires **Rust 1.98+**, whereas
`Kani`, `Verus`, and `Charon`/`Aeneas` track pinned compiler releases that may
trail the newest stable `rustc`.

**Architectural solution**: Split Pinto into a clean three-crate Cargo workspace
with strict dependency boundaries:

```text
crates/
  pinto-decimal/   # Zero heavy deps: pure compact Decimal + arithmetic (Kani + Verus + Miri + Lean 4)
  pinto-core/      # Pure ledger model, lexer, parser, dense engine, reports (no Tokio/Topcoat/fs)
  pinto-app/       # Loader/watcher, Topcoat 0.9 web server, CLI, agent protocol (Rust 1.98+)
```

Benefits:
1. `pinto-decimal` and `pinto-core` compile cleanly under pinned `Kani`,
   `Verus`, and `Charon` toolchains without ever touching Tokio, Topcoat, Clap,
   or HTTP/TLS crates.
2. Verification compilation time drops by an order of magnitude.
3. Extraction of `pinto-core` into Lean 4 via `Charon`/`Aeneas` stays strictly
   within pure safe Rust—no async runtime, mutexes, or OS FFI in the proof
   kernel.

## 4. Verification-guided optimization blueprint

Each optimization below is **gated by explicit formal proof obligations**. No
optimization ships until its proof gate passes in CI.

### OPT-1: 16-byte `Copy` compact `Decimal` + `i64` arithmetic fast path

- **Target**: `crates/pinto-decimal` (currently `src/decimal.rs`).
- **Optimization**:
  1. Add an **`i64` fast path** for addition, subtraction, multiplication, and
     division when both operands fit within `i64` (`<= 18` significant digits)
     and `|scale_a - scale_b| <= 9`. This avoids software 128-bit division
     (`__udivti3`) for virtually all financial amounts.
  2. Pack inline decimals into a **16-byte `Copy` representation** (e.g., 112-bit
     signed mantissa covering 33 decimal digits—five digits wider than Pinto's
     28-digit arithmetic context—plus signed scale and overflow tag/handle to an
     arena-backed `BigDecimal` pool for >33-digit literals up to 4,096 digits).
- **Expected impact**: `Decimal` **24 B → 16 B** (-33%), `Amount` **40 B → 20 B**
  (with `CurId`), eliminates `Decimal::clone()` branches across engine and
  reports, and speeds up arithmetic-heavy transaction/report loops.
- **Failure modes prevented**: Signed overflow at `i64::MIN`/`i128::MIN`, scale
  underflow/overflow, half-even tie-breaking drift on repeating decimals,
  dropped rounding on divisor `== 1` (like `D-8`), UB in tag-bit decoding.
- **Formal proof gate**:
  - **Kani**: Exhaustive bit-vector proofs over symbolic `i64`/`i128` inputs and
    scales verifying:
    - `add_i64_fast(a, b) == add_ref(a, b)` (and `sub`, `mul`, `div`, `context`,
      `with_scale_round_half_even`, `cmp`).
    - Exact round-trip `Decimal::from_str(&d.to_string()) == Ok(d)` on inline
      values and memory safety of `src/decimal.rs:348` (`pos <= buf.len()` and
      every written byte `< 0x80`).
  - **Miri**: Zero UB across all edge-case unit and Bolero tests.
  - **Lean 4 (`bv_decide`)**: Theorem proving 28-digit half-even `divide_inline`
    refines exact rational 28-significant-digit half-even rounding `round_28_even(a / b)`.

### OPT-2: Dense integer IDs (`AcctId`, `CurId`, `FileId`), flat `PostingPool` arena, and `PostingExtras`

- **Target**: `crates/pinto-core` (`model`, `engine`, `reports`).
- **Optimization**:
  1. Replace repeated `SharedStr` fields inside `Entry`, `Posting`, `Position`,
     and `Source` with compact interned handles: `AcctId(u32)`, `CurId(u16)`,
     `FileId(u32)`, backed by a single `SymbolTable` on `Snapshot` (retaining
     full string serialization on external JSON/API boundaries).
  2. Store all postings in a single contiguous `Vec<Posting>` (`PostingPool`) on
     `Parsed`/`Snapshot`; each `Directive::Transaction` stores a compact
     `PostingSpan { start: u32, len: u16 }` instead of a heap-allocated
     `Vec<Posting>`.
  3. Move rare posting fields (`cost`, `price`, `metadata`, `flag`) behind a
     single optional side-table index (`extras: u32`, `u32::MAX` = none).
  4. Replace `HashMap<SharedStr, ...>` in `Engine.accounts`, `Engine.positions`,
     `Engine.pads`, and `reports::build` with dense `Vec<...>` indexed directly
     by `AcctId` and `CurId` (with precomputed account-parent index for O(1)
     parent balance aggregation!).
- **Expected impact**: `Posting` **112 B → 32–40 B** (~3x reduction), `Entry`
  **152 B → 56–64 B** (~2.5x reduction, 1 entry per 64-byte cache line),
  **>90% reduction in heap allocations**, and **2x–4x faster accounting & report
  replay** from eliminating string hashing and atomic `Arc` refcounting.
- **Failure modes prevented**: Out-of-bounds panics on dense tables, ID aliasing
  across cached files, lexicographical sort-order drift in JSON/balance output,
  parent-prefix false matches (`Assets:Cash` vs `Assets:Cash-Box`).
- **Formal proof gate**:
  - **Verus**:
    - Bijective interner invariant: `id < table.len()` and
      `table.lookup(table.intern(s)) == s`.
    - Bounds invariant: every `PostingSpan` satisfies
      `start + len <= pool.len()` and every `AcctId`/`CurId` is valid in
      `Engine` dense arrays (proving panic-free indexing with zero runtime
      checks needed for soundness).
    - Inductive inventory invariants on dense `Vec<Vec<Position>>`:
      `BalancesMatchPositions`, `NoZeroLotsInEngine`, `StrictNoMixedSignLots`,
      and `merge_lots_average` conservation.
  - **Aeneas → Lean 4**: Observational refinement theorem proving that for any
    sequence of directives, `DenseEngine` followed by symbol decoding produces
    the **exact same** `balances`, `positions`, and `diagnostics` as the
    abstract string-keyed reference semantics.

### OPT-3: Formally verified fast-path transaction solvers

- **Target**: `crates/pinto-core/src/engine.rs`.
- **Optimization**:
  1. Keep `transaction_uncosted_in_place` and add a **2-posting exact-match fast
     path** (handling the most common transaction shape—two complete, uncosted,
     unpriced postings in the same currency whose amounts sum to zero—with zero
     allocations and no `SmallCurrencyMap`).
  2. Share exact validation predicates (`check_same_currency`, tolerance bounds,
     rounding-account insertion) as single-source helpers.
- **Expected impact**: Further cuts per-transaction accounting time while
  eliminating temporary `Vec`/`SmallCurrencyMap` allocations.
- **Failure modes prevented**: Fast-path semantic drift (such as `D-1` or `D-2`
  bypassing a check present only in the general solver) or broken atomic
  rollback on partial failure.
- **Formal proof gate**:
  - **Kani** (using `-Zfunction-contracts` and `stub_verified`): For all symbolic
    uncosted transactions up to `N = 6` postings across up to `C = 3`
    currencies (with arbitrary amounts, optional prices, optional single unknown
    posting, and arbitrary valid `Settings`), prove:
    ```rust
    assert_eq!(
        run_fast_uncosted(&tx, &settings),
        run_general_transaction(&tx, &settings),
    );
    ```
    checking exact equality of `Ok(resolved_postings)` AND `Err(code)` AND
    zero mutation of `postings`/`inventory` on `Err`.

### OPT-4: Event-driven hybrid watcher and date-checkpointed incremental evaluation

- **Target**: `crates/pinto-app/src/loader.rs`, `src/web.rs`, and `pinto-core`.
- **Optimization**:
  1. **Hybrid watcher**: Combine OS filesystem notifications (`inotify`/`kqueue`)
     with bounded metadata + content-digest verification (keeping Pinto's
     content-hash guarantee so timestamp-preserving edits are never missed,
     while avoiding full-tree reads and directory walks when idle).
  2. **Incremental document directory pruning**: Re-walk only directories with
     changed mtime/events or changed declared-account sets, while keeping full
     reconciliation on fallback ticks.
  3. **Date-checkpointed `Engine` evaluation**: Snapshot compact `Engine` state
     at deterministic chronological boundaries (e.g., year boundaries). On a
     file edit, compute `min_dirty_date` across added/removed/modified entries;
     if no global invalidator changed (`option`, `pad` spanning the checkpoint,
     `open`/`close` affecting earlier dates), resume evaluation from the latest
     checkpoint strictly before `min_dirty_date` instead of re-evaluating the
     full ledger history.
- **Expected impact**: Idle poll latency drops from tens of milliseconds to
  **sub-millisecond**; single-file edit reloads on large multi-year ledgers drop
  by **5x–15x**.
- **Failure modes prevented**: Stale snapshots after rapid save/rename/delete,
  missed glob matches, out-of-order SSE revisions, stale checkpoint reuse when
  an edit modifies an `option`, `pad`, earlier lot acquisition, or `open`/`close`
  directive.
- **Formal proof gate**:
  - **TLA+ (`TLC` + `Apalache` + Specular trace validation)**:
    - Model `loader::Cache`, `speculative_declared`/`speculative_docs`,
      `expand_glob_fast`, `AppState::refresh`, and SSE `watch::channel`.
    - Prove safety invariants:
      - `NoStaleSnapshot`: After quiescence, served snapshot equals fresh
        from-scratch `load(root)`.
      - `MonotonicPublication`: Concurrent refreshes never overwrite a newer
        revision with an older scan.
      - `DeterministicOrder`: Parallel Rayon glob/document discovery yields the
        exact same sorted entry list and revision digest regardless of worker
        scheduling.
      - `CheckpointSoundness`: For every edit (including `option`, `pad`,
        `open`/`close`, backdated lot acquisition, and deletion),
        `EvalIncremental(checkpoints, edit) == EvalFull(new_entries)`.
    - Validate real Pinto watcher & reload traces against `TraceLoader.tla` via
      Specular.
  - **Deterministic Simulation Testing (DST)**: Scripted virtual filesystem
    injecting atomic renames, partial writes, symlink swaps, missing includes,
    and concurrent HTTP/SSE reads against a fresh-load oracle.

### OPT-5: Verified byte-streaming / SWAR lexer and zero-allocation number parser

- **Target**: `crates/pinto-core/src/syntax/lex.rs`.
- **Optimization**:
  1. Parse integer/decimal literals directly into `i64`/`i128` mantissa + scale
     while scanning commas in a single pass (falling back to `BigDecimal` only
     when >33 digits or >18 digits overflow), eliminating intermediate `String`
     allocations for comma-grouped numbers.
  2. Accelerate whitespace, comment-to-EOL, and word-boundary scanning with
     bounded SWAR (`u64` 8-byte chunks) or lookup-table byte scanning.
- **Expected impact**: Cuts parse-phase CPU and temporary allocations by
  **20%–40%**.
- **Failure modes prevented**: Out-of-bounds reads at buffer end, splitting
  multi-byte UTF-8 codepoints, mis-computing column numbers on tabs/UTF-8,
  accepting malformed comma placements or >4,096-digit DoS literals.
- **Formal proof gate**:
  - **Kani + Bolero**:
    - Panic-freedom and bounds safety on arbitrary symbolic byte slices up to
      64 bytes (exhaustive via Kani) and unbounded inputs via libFuzzer
      (Bolero).
    - Differential equivalence proof: `lex_fast(input) == lex_reference(input)`
      for tokens, exact `(line, column)` spans, and diagnostics.
    - Exact number-parse equivalence: `parse_decimal_fast(bytes) == BigDecimal::from_str(stripped)`.
  - **Miri**: Zero UB on any SWAR/slice code.

### OPT-6: Verified report valuation and cached currency graph (`Rates`)

- **Target**: `crates/pinto-core/src/reports.rs`.
- **Optimization**:
  1. Index `Rates` and `inventory` by `CurId`/`AcctId` dense arrays instead of
     `BTreeMap<SharedStr, ...>`.
  2. Cache period-end balance snapshots on `Snapshot` for repeated report
     queries (different intervals/currencies/bases over the same revision)
     without re-scanning all historical transactions on every HTTP request.
- **Expected impact**: Repeated dashboard/report queries drop to near-instant
  valuation while eliminating per-request `BTreeMap` allocations.
- **Failure modes prevented**: `full` vs `balance_only` valuation mismatch (as
  in `D-3`), stale FX rates across price updates, infinite/zero-price reciprocal
  division, wrong cost fallback on zeroed accounts.
- **Formal proof gate**:
  - **Kani**: Verify `Rates::observe` + `Rates::rate` (BFS shortest-hop
    determinism, zero-price replacement removes stale inverse edge, no division
    by zero, same-currency rate is always exactly `1`).
  - **TLA+ / Verus**: Prove `reports::build(full, as_of)` and
    `reports::build(balance_only, as_of)` agree identically on `assets`,
    `liabilities`, `net_worth`, and `cost_fallback` for both `Basis::Market` and
    `Basis::Cost` across all 7 booking methods.

### OPT-7: Verified HTTP security envelope and resource limits

- **Target**: `crates/pinto-app/src/web.rs`, `src/api.rs`, `src/loader.rs`.
- **Optimization / Hardening**: Keep zero-allocation header/query validation
  while proving security invariants cannot regress under refactors.
- **Formal proof gate**:
  - **Kani**:
    - `check_origin`: Prove no crafted `Host` (including malformed IPv6
      brackets, embedded ports, userinfo `@`, trailing dots, case variants) or
      `Origin` header can bypass `allowed_hosts`.
    - Upload filename/path validator: Prove every accepted path resolves
      strictly inside `upload_dir` with zero traversal (`..`), zero path
      separators, zero NUL bytes, and bounded length.
    - Pagination and filter bounds (`limit`, `offset`, date range `< 50 years`,
      body limit `<= 1 MiB` for `/api/validate`, `<= 20 MiB` for uploads).

## 5. Master invariant catalog

Every verification layer traces back to a single versioned catalog of formal
properties:

| ID | Property | Primary layers |
| --- | --- | --- |
| **INV-1** | **Double-Entry Conservation**: For every currency without cross-currency conversion or tolerance rounding, `Σ_a balance(a, c) = 0` and `Assets + Liabilities + Equity + Income + Expenses = 0`. | TLA+, Lean 4, Property tests |
| **INV-2** | **Position–Balance Consistency**: `Snapshot.balances[a][c]` equals the exact decimal sum of `Position.units` for `(a, c)` in `Snapshot.positions`. | Verus, TLA+, Lean 4 |
| **INV-3** | **No Zero Lots**: No `Position` in engine or report inventory has `units == 0`. | Verus, TLA+, Kani |
| **INV-4** | **Strict Lot Sign Discipline**: Under non-`NONE` booking, no account holds opposite-sign costed lots of the same currency, and no costed acquisition succeeds against an opposite-sign uncosted position. | Verus, TLA+ |
| **INV-5** | **Cost-Basis Conservation**: Total held cost basis across all lots equals cumulative acquisition cost minus cumulative reduction cost (exact for terminating divisions, bounded within 28-digit half-even context otherwise). | Lean 4, TLA+ |
| **INV-6** | **Atomic Transaction Rollback**: A rejected transaction never mutates `positions`, `balances`, or `accounts`, and preserves its original unmutated postings for diagnostics. | Kani, TLA+, Property tests |
| **INV-7** | **Decimal Context Exactness**: Every inline `i64`/`i128` operation matches 28-digit half-even `BigDecimal` semantics with zero silent overflow and zero panic. | Kani, Miri, Lean 4 |
| **INV-8** | **Fast-Path & Dense-Layout Equivalence**: Fast transaction paths, compact `Decimal`, dense `AcctId`/`CurId`/`PostingPool`, and incremental checkpoints are observationally identical to the reference specification. | Kani, Verus, Lean 4 |
| **INV-9** | **Report Replay Parity**: `reports::build(full, as_of)` equals `reports::build(balance_only, as_of)` for all booking methods, bases, and price histories. | TLA+, Verus, Property tests |
| **INV-10** | **Acyclic Pad Convergence & Cycle Termination**: Acyclic chained pads converge to satisfy all Pass-1-padded balance assertions; self-pads never generate transactions; cyclic pads terminate in bounded passes with `balance.mismatch`. | TLA+ (TLC + Apalache), Kani |
| **INV-11** | **Live Reload Consistency & Determinism**: Reload publication is monotonic, never serves a stale snapshot after quiescence, and produces identical entry ordering and revision hashes regardless of Rayon thread scheduling. | TLA+ (TLC + Apalache), DST |
| **INV-12** | **Security & Resource Bounds**: All HTTP routes enforce Host/Origin checks, uploads remain strictly confined without overwrite, and all parser/loader resource limits hold without panic or OOM. | Kani, Bolero, Miri |

## 6. Phased implementation roadmap and CI tiering

### Phase 0 — Foundation (Completed)

- [x] Specular TLA+/TLC model of `src/engine.rs` & `src/reports.rs` (`base.tla`,
  `MC.tla`, `Trace.tla`), 6 validated real Pinto traces, 20.3M post-fix states
  checked with 0 violations.
- [x] 11 confirmed defects (`D-1`–`D-11`) fixed with regression tests and 150
  randomized property trials in `tests/verification.rs`.

### Phase 1 — Automated proof infrastructure & arithmetic/fast-path locks (Weeks 1–2)

1. Extract `crates/pinto-decimal` and `crates/pinto-core` in a Cargo workspace
   while keeping the root binary/package interface unchanged.
2. Add pinned `kani`, `miri`, and `tla2tools` devShells to `flake.nix` (dev/CI
   only; zero binary/license impact).
3. Commit cleaned, independently authored CC0 TLA+ specifications under
   `formal/tla/` with a reproducible trace-validation runner against synthetic
   fixtures.
4. Write **Kani + Bolero** proof harnesses for:
   - `pinto-decimal`: all arithmetic ops, `divide_inline`, `context`, and the
     `unsafe` UTF-8 conversion at `src/decimal.rs:348`.
   - `engine`: `transaction_uncosted_in_place ≡ transaction_uncosted ≡ transaction`.
   - `web`: `check_origin` and upload filename confinement.
   - `lex`: panic-freedom and slice bounds on arbitrary UTF-8 inputs.
5. **Exit gate**: `Miri` + Phase 1 `Kani` proofs + `Trace.tla` green in CI.

### Phase 2 — Verified memory & speed breakthrough: OPT-1 + OPT-2 + OPT-5 (Weeks 3–5)

1. Add synthetic scale benchmark generator (`scripts/synth-bench.py`, 100%
   invented multi-year ledgers at 10k, 50k, and 100k transactions measuring cold
   load, accounting time, report time, unchanged poll, and peak RSS).
2. Implement **OPT-1** (16-byte `Copy` `Decimal` + `i64` fast path) gated by
   Kani bit-exact equivalence proofs.
3. Implement **OPT-2** (dense `AcctId`/`CurId`/`FileId`, flat `PostingPool`,
   `PostingExtras`, dense `Vec`-indexed `Engine` & `reports`) gated by **Verus**
   bounds/bijection/inventory invariants and synthetic scale benchmarks verifying
   expected RSS (target >= 40% reduction) and accounting throughput (target >= 2x
   speedup).
4. Implement **OPT-5** (single-pass decimal parse + SWAR byte scanning) gated by
   Kani/Bolero differential lexer equivalence and Miri.
5. **Exit gate**: All Kani + Verus + Miri proofs pass; synthetic benchmarks show
   measurable RSS and latency wins; zero regressions on `scripts/compare.py`.

### Phase 3 — Verified concurrency & sub-millisecond live reload: OPT-4 + OPT-6 (Weeks 6–8)

1. Author `formal/tla/LoaderWatcher.tla` and `formal/tla/IncrementalEval.tla`
   covering `loader::Cache`, `speculative_docs`, `expand_glob_fast`, SSE
   publication, and date-checkpointed evaluation.
2. Verify with **TLC** (exhaustive concurrency interleavings + Specular trace
   validation) and **Apalache** (symbolic checking of large numeric/date domains
   and chained-pad graphs).
3. Implement **OPT-4** (event-driven hybrid watcher + date-checkpointed
   incremental evaluation) and **OPT-6** (dense cached `Rates` & period
   snapshots), plus a Deterministic Simulation Testing (DST) suite for
   filesystem races.
4. **Exit gate**: Zero TLC/Apalache violations, trace validation passing on live
   reload traces, idle poll < 1 ms on synthetic 50k-entry ledger.

### Phase 4 — Unbounded mathematical certification in Lean 4 (Weeks 9–12)

1. Configure **Charon + Aeneas** extraction on `crates/pinto-decimal` and the
   pure accounting kernel of `crates/pinto-core` into `formal/lean/`.
2. Machine-check unbounded theorems in **Lean 4**:
   - `INV-1` (Global Double-Entry Conservation for arbitrary ledger length).
   - `INV-5` (Cost-Basis Conservation across booking methods).
   - `INV-7` (Exact 28-digit half-even rounding refinement for `pinto-decimal`).
   - `INV-8` (Refinement of `DenseEngine` and `IncrementalEval` to reference
     semantics).
3. **Exit gate**: `lake build` checks every theorem with **0 `sorry` axioms** in
   nightly/release CI.

### CI verification tiering

To keep developer feedback fast while maintaining strong guarantees:

| Tier | Trigger | Budget | Checks |
| --- | --- | --- | --- |
| **Tier 1 (Fast Gate)** | Every PR & push | < 2 min | `cargo fmt`, `cargo clippy -D warnings`, `cargo test` (incl. `verification.rs` property tests), `demo check`, JS tests, `server-smoke.mjs`, `Miri` on `pinto-decimal` & `lex`, fast `Kani` contracts (`decimal`, `check_origin`, `SmallCurrencyMap`), `Trace.tla` trace checks |
| **Tier 2 (Deep Verification)** | Nightly & pre-release | 15–30 min | Full `Kani` equivalence proofs (`fast ≡ general`, lexer equivalence), `Verus` dense-engine proofs, exhaustive `TLC` + symbolic `Apalache` sweeps, Lean 4 `lake build`, 10-minute `Bolero` fuzz campaign, synthetic scale/RSS benchmark regression check |
| **Tier 3 (Local Oracle)** | Developer machine (never CI) | On demand | `scripts/compare.py` aggregate-only differential comparison against Beancount on authorized local inputs |

## 7. Governance, licensing, privacy, and honest boundaries

- **Cleanroom & CC0-1.0**: All TLA+ models, Kani/Bolero/Verus harnesses, Lean 4
  proofs, and synthetic benchmark generators are independently authored under
  CC0-1.0. External verification tools (`Kani`, `Verus`, `Lean 4`, `Apalache`,
  `TLC`, `Miri`) live strictly in development/CI Nix shells and are never linked
  into the Pinto binary.
- **Private-data isolation**: Formal traces, fuzz corpora, counterexamples, and
  published benchmarks use exclusively invented synthetic ledgers. Private
  ledgers are never read by CI, never stored in corpora, and never appear in
  logs or docs.
- **Trusted Computing Base (TCB) boundaries**: Formal proofs over Pinto assume
  correctness of the Rust compiler (`rustc`/LLVM), OS kernel/filesystem
  primitives, `BigDecimal` (for >35-digit overflow fallback), `serde_json`, and
  Topcoat's HTTP transport layer. Any future `unsafe` optimization must carry
  both a `Miri` test and a `Kani` safety proof; otherwise safe Rust remains
  mandatory.

## 8. Implemented verification results & synthetic scale benchmarks

All four phases of the core verification and verification-guided optimization
plan are implemented and reproducible via [`scripts/verify-formal.sh`](https://github.com/ryantm/pinto/blob/main/scripts/verify-formal.sh),
[`flake.nix`](https://github.com/ryantm/pinto/blob/main/flake.nix) (`nix develop .#verification`), and
[`scripts/synth-bench.py`](https://github.com/ryantm/pinto/blob/main/scripts/synth-bench.py).

### Formal verification artifacts & checked guarantees

| Layer | Artifact | Scope & Verified Result |
| --- | --- | --- |
| **Lean 4.35.0** | `formal/lean/PintoProofs.lean` | **0 `sorry`, 0 errors, 0 warnings** — machine-checked unbounded theorems: `double_entry_conservation`, `accounting_equation`, `mergeLots_conserves_units`, `mergeLots_conserves_cost`, `dense_engine_refines_string_engine`, `incremental_checkpoint_matches_full`, `pack_unpack_bv128`, `pack_unpack_inline119` (`bv_decide` bit-exact 119-bit signed `Decimal` + `NonZeroU64` niche proof), `exact_u64_div_sound`, `pad_transfer_balanced`. |
| **TLA+ / TLC** | `formal/tla/Accounting.tla`, `MC_Accounting_*.cfg`, `Trace_Accounting.tla` | **20.3M states / 5.64M distinct, 0 violations** across all 15 accounting, lot-booking, padding, and report invariants; **6/6** synthetic execution traces validated. |
| **TLA+ / TLC** | `formal/tla/LoaderWatcher.tla`, `MC_LoaderWatcher.cfg` | **58,502 states / 27,503 distinct, 0 violations** across monotonic reload publication, quiescence freshness, revision consistency, and date-checkpoint invalidation invariants. |
| **Kani 0.68 / CBMC 6.11** | `crates/pinto-decimal/src/lib.rs` (`#[cfg(kani)]`) | **7/7 harnesses verified (1,299/1,299 checks, 0 failures)**: `kani_pack_unpack_inline119_roundtrip` (`size_of::<Decimal>() == 16`, `Option<Decimal> == 16`), `kani_u128_digits_exact` (caught & fixed a real 39-digit OOB bug), `kani_fmt_inline_unsafe_utf8_sound`, `kani_add_inline_commutative_and_sound`, `kani_cmp_inline_total_order`, `kani_divide_inline_divisor_one_respects_28_digits`, `kani_divide_inline_exact_u64_sound`. |
| **Miri (Strict Provenance)** | `crates/pinto-decimal/src/lib.rs` | **6/6 tests passed under `MIRIFLAGS=-Zmiri-strict-provenance`**, proving 0 UB, 0 provenance violations, and 0 memory leaks across `union Lo` inline/heap ownership, `Clone`, `Drop`, `Hash`, and `from_utf8_unchecked`. |
| **Equivalence, Security & DST** | `src/engine.rs`, `src/web.rs`, `tests/verification.rs` | **74/74 workspace tests passing**: 150 randomized property trials, `OPT-2A` undo-log rollback equivalence, `OPT-3` `transaction_uncosted_in_place ≡ transaction_uncosted ≡ transaction`, `OPT-4` `evaluate_incremental ≡ evaluate` across late/backdated/option/declared/pad edits, 14-step filesystem reload DST, and `OPT-7` RFC 3986 `Host`/`Origin` hardening (fixing `[::1]evil.com`, unclosed `[::1`, and non-numeric port bypasses), upload filename confinement, and `syntax::date` fuzzing. |

### Verification-guided performance & memory results (100% invented synthetic ledgers)

Measured with `python3 scripts/synth-bench.py --pinto ./target/release/pinto` on
independently invented multi-file synthetic ledgers (14 files: mixed salaries,
FIFO & AVERAGE stock buys/sells, cross-currency EUR/USD conversions, repeating
total-cost divisions, inferred expenses, and exact transfers):

| Synthetic Benchmark | Baseline (before) | After OPT-1..OPT-6 | Improvement |
| --- | ---: | ---: | ---: |
| **50k tx (52,515 entries) — Cold load** | `3,683.23 ms` | **`155.39 ms`** | **23.7× faster** |
| **50k tx — Accounting evaluation** | `3,551.55 ms` | **`98.97 ms`** | **35.9× faster** |
| **50k tx — Cached load** | `6,990.40 ms` | **`129.39 ms`** | **54.0× faster** |
| **50k tx — Read + parse** | `82.45 ms` | **`51.92 ms`** | **1.59× faster** |
| **50k tx — CLI `pinto check`** | `3,416.76 ms` | **`257.37 ms`** | **13.3× faster** |
| **50k tx — Full financial report** | `311.11 ms` | **`52.19 ms`** | **5.96× faster** |
| **50k tx — Peak RSS** | `37.22 MiB` | **`35.16 MiB`** | **-2.06 MiB (-5.5%)** |
| **10k tx (10,515 entries) — Cold load** | `188.34 ms` | **`40.92 ms`** | **4.60× faster** |
| **10k tx — Accounting evaluation** | `161.05 ms` | **`26.08 ms`** | **6.18× faster** |
| **10k tx — Full financial report** | `42.01 ms` | **`21.66 ms`** | **1.94× faster** |
| **`size_of::<Decimal>()` / `Option<Decimal>`** | `24 B / 24 B` | **`16 B / 16 B`** | **-33.3%** |

### Explicit remaining future work

To keep compatibility and verification claims strictly honest:
- The Lean 4 theorems in `formal/lean/PintoProofs.lean` verify mathematical models
  of Pinto's algorithms and bit-layouts rather than compiler-extracted Rust MIR
  (automated `Charon`/`Aeneas` extraction remains future work).
- `OPT-2` implemented indexed `AccountLots`, `TxnUndoLog` atomic staging, and
  payee interning; a full dense `AcctId`/`CurId`/`PostingPool` arena with `Verus`
  Rust proofs remains future work if deeper RSS cuts are desired.
- Live reload combines content-hashed `loader::Cache` polling with
  date-checkpointed `engine::EvalCache`; an OS event-driven (`notify`) hybrid
  watcher remains future work.
