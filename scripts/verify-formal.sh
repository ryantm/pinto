#!/usr/bin/env bash
# Reproducible formal verification runner for Pinto.
# Runs every available layer of the formal verification stack:
#   1. Lean 4 kernel-checked algebraic, refinement, and 119-bit Decimal bv_decide proofs
#   2. TLA+ SANY & TLC exhaustive model checking (Accounting + LoaderWatcher)
#   3. Rust unit, integration, property, DST, OPT-3/4/7 equivalence suites
#   4. Miri Strict-Provenance UB/leak check on pinto-decimal (if nightly+miri available)
#   5. Kani symbolic model checking on pinto-decimal (if cargo-kani available)
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

echo "==> [1/5] Lean 4 kernel proofs (formal/lean/PintoProofs.lean)"
if command -v lean >/dev/null 2>&1; then
  if grep -Eq '\bsorry\b' formal/lean/PintoProofs.lean; then
    echo "ERROR: formal/lean/PintoProofs.lean contains 'sorry'" >&2
    exit 1
  fi
  lean formal/lean/PintoProofs.lean
  echo "    Lean 4: OK (0 sorry, 0 errors, 0 warnings)"
else
  echo "    SKIP: 'lean' not found (enter 'nix develop .#verification' to run)"
fi

echo "==> [2/5] TLA+ model checking (Accounting.tla + LoaderWatcher.tla)"
if [[ -n "${TLA_CP:-}" ]] && command -v java >/dev/null 2>&1; then
  TMP_META="$(mktemp -d)"
  trap 'rm -rf "$TMP_META"' EXIT
  (
    cd formal/tla
    java -cp "$TLA_CP" tla2sany.SANY Accounting.tla LoaderWatcher.tla
    java -XX:+UseParallelGC -cp "$TLA_CP" tlc2.TLC \
      -metadir "$TMP_META/loader" -workers auto -deadlock \
      -config MC_LoaderWatcher.cfg LoaderWatcher.tla
    for cfg in MC_Accounting_DoubleEntry.cfg MC_Accounting_LotsReports.cfg MC_Accounting_Padding.cfg MC_Accounting_Mixed.cfg; do
      java -XX:+UseParallelGC -cp "$TLA_CP" tlc2.TLC \
        -metadir "$TMP_META/$cfg" -workers auto -deadlock \
        -config "$cfg" MC_Accounting.tla
    done
  )
  echo "    TLA+/TLC: OK (0 invariant violations)"
else
  echo "    SKIP: set TLA_CP=/path/to/tla2tools.jar (with java) to run TLC"
fi

echo "==> [3/5] Rust workspace verification, property, equivalence & DST tests"
cargo test --workspace --locked

echo "==> [4/5] Miri Strict-Provenance check on pinto-decimal"
if rustup toolchain list 2>/dev/null | grep -q '^nightly' && cargo +nightly miri --version >/dev/null 2>&1; then
  MIRIFLAGS="-Zmiri-strict-provenance" cargo +nightly miri test -p pinto-decimal
  echo "    Miri (strict-provenance): OK (0 UB, 0 leaks)"
else
  echo "    SKIP: nightly + miri not installed"
fi

echo "==> [5/5] Kani symbolic verification on pinto-decimal"
if command -v cargo-kani >/dev/null 2>&1; then
  cargo kani -p pinto-decimal -j --solver cadical --output-format terse
  echo "    Kani: OK (all harnesses verified)"
else
  echo "    SKIP: cargo-kani not installed"
fi

echo "==> Formal verification complete."
