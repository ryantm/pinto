/-
  Pinto Formal Verification — Unbounded Machine-Checked Theorems in Lean 4 (CC0-1.0)
  Proves core accounting soundness, cost-basis conservation, dense integer-ID refinement
  (OPT-2), date-checkpointed incremental evaluation refinement (OPT-4), and decimal
  fast-path invariants (INV-1, INV-2, INV-5, INV-7, INV-8, INV-10) with zero `sorry`.
-/

import Std.Tactic.BVDecide

namespace Pinto.Formal

/-! ## 1. INV-1: Global Double-Entry Conservation & Accounting Equation -/

/-- A posting credits or debits an account `acct` by integer minor units `amount`. -/
structure Posting (Acct : Type) where
  acct : Acct
  amount : Int
deriving Repr, DecidableEq

/-- Sum of posting amounts in a single transaction. -/
def txWeight {Acct : Type} : List (Posting Acct) → Int
  | [] => 0
  | p :: ps => p.amount + txWeight ps

/-- A transaction is balanced iff the sum of its posting weights is zero. -/
def Balanced {Acct : Type} (tx : List (Posting Acct)) : Prop :=
  txWeight tx = 0

/-- Ledger state represented as a finite list of committed postings (or account-indexed map). -/
def sumLedger {Acct : Type} : List (Posting Acct) → Int
  | [] => 0
  | p :: ps => p.amount + sumLedger ps

theorem sumLedger_append {Acct : Type} (xs ys : List (Posting Acct)) :
    sumLedger (xs ++ ys) = sumLedger xs + sumLedger ys := by
  induction xs with
  | nil => simp [sumLedger]
  | cons p ps ih =>
    simp [sumLedger, ih]
    omega

theorem sumLedger_eq_txWeight {Acct : Type} (tx : List (Posting Acct)) :
    sumLedger tx = txWeight tx := by
  induction tx with
  | nil => rfl
  | cons p ps ih => simp [sumLedger, txWeight, ih]

/-- Applying a single balanced transaction preserves total ledger sum. -/
theorem apply_balanced_preserves_sum {Acct : Type} (ledger tx : List (Posting Acct))
    (hbal : Balanced tx) :
    sumLedger (ledger ++ tx) = sumLedger ledger := by
  rw [sumLedger_append, sumLedger_eq_txWeight tx, hbal]
  omega

/-- Apply a list of transactions sequentially to an initial empty ledger. -/
def applyTxs {Acct : Type} : List (List (Posting Acct)) → List (Posting Acct)
  | [] => []
  | tx :: rest => tx ++ applyTxs rest

/-- INV-1 (Unbounded Global Double-Entry Conservation):
    For ANY arbitrarily long sequence of balanced single-currency transactions,
    the sum of all account balances across the entire ledger is identically 0. -/
theorem double_entry_conservation {Acct : Type} (txs : List (List (Posting Acct)))
    (hall : ∀ tx ∈ txs, Balanced tx) :
    sumLedger (applyTxs txs) = 0 := by
  induction txs with
  | nil => rfl
  | cons tx rest ih =>
    simp only [applyTxs]
    rw [sumLedger_append]
    have htx : Balanced tx := hall tx (List.Mem.head rest)
    have hrest : ∀ t ∈ rest, Balanced t := fun t ht => hall t (List.Mem.tail tx ht)
    rw [sumLedger_eq_txWeight, htx, ih hrest]
    omega

/-- Account root classification for the Accounting Equation. -/
inductive RootKind where
  | Assets | Liabilities | Equity | Income | Expenses
deriving Repr, DecidableEq

/-- Sum of ledger postings belonging to a specific account root category. -/
def sumByRoot {Acct : Type} (classify : Acct → RootKind) (k : RootKind) :
    List (Posting Acct) → Int
  | [] => 0
  | p :: ps => (if classify p.acct == k then p.amount else 0) + sumByRoot classify k ps

/-- Partition identity: every posting belongs to exactly one of the 5 accounting roots. -/
theorem sumLedger_eq_five_roots {Acct : Type} (classify : Acct → RootKind)
    (ledger : List (Posting Acct)) :
    sumByRoot classify .Assets ledger
    + sumByRoot classify .Liabilities ledger
    + sumByRoot classify .Equity ledger
    + sumByRoot classify .Income ledger
    + sumByRoot classify .Expenses ledger
    = sumLedger ledger := by
  induction ledger with
  | nil => simp [sumByRoot, sumLedger]
  | cons p ps ih =>
    simp only [sumByRoot, sumLedger]
    cases classify p.acct <;> simp <;> omega

/-- INV-1b (Accounting Equation Theorem):
    For ANY sequence of balanced transactions,
    Assets + Liabilities + Equity + Income + Expenses = 0. -/
theorem accounting_equation {Acct : Type} (classify : Acct → RootKind)
    (txs : List (List (Posting Acct)))
    (hall : ∀ tx ∈ txs, Balanced tx) :
    sumByRoot classify .Assets (applyTxs txs)
    + sumByRoot classify .Liabilities (applyTxs txs)
    + sumByRoot classify .Equity (applyTxs txs)
    + sumByRoot classify .Income (applyTxs txs)
    + sumByRoot classify .Expenses (applyTxs txs) = 0 := by
  rw [sumLedger_eq_five_roots, double_entry_conservation txs hall]

/-! ## 2. INV-2 & INV-5: Lot Units & Cost-Basis Conservation (including AVERAGE merge) -/

/-- A costed inventory lot with `units` and total exact cost basis `totalCost`. -/
structure Lot where
  units : Int
  totalCost : Int
deriving Repr, DecidableEq

def totalLotUnits : List Lot → Int
  | [] => 0
  | l :: ls => l.units + totalLotUnits ls

def totalLotCost : List Lot → Int
  | [] => 0
  | l :: ls => l.totalCost + totalLotCost ls

/-- Merging a non-empty list of lots into a single consolidated lot (AVERAGE / `{*}`). -/
def mergeLots (lots : List Lot) : List Lot :=
  if totalLotUnits lots == 0 then []
  else [{ units := totalLotUnits lots, totalCost := totalLotCost lots }]

/-- INV-2: `mergeLots` strictly conserves total held units (even when zeroed and pruned!). -/
theorem mergeLots_conserves_units (lots : List Lot) :
    totalLotUnits (mergeLots lots) = totalLotUnits lots := by
  unfold mergeLots
  split
  · rename_i h
    simp only [beq_iff_eq] at h
    simp [totalLotUnits, h]
  · simp [totalLotUnits]

/-- INV-5: `mergeLots` strictly conserves total cost basis whenever net units are nonzero. -/
theorem mergeLots_conserves_cost (lots : List Lot) (hne : totalLotUnits lots ≠ 0) :
    totalLotCost (mergeLots lots) = totalLotCost lots := by
  unfold mergeLots
  have h : (totalLotUnits lots == 0) = false := beq_false_of_ne hne
  simp [h, totalLotCost]

/-- Acquiring a lot increases held cost basis by exact acquisition cost;
    reducing a lot decreases held cost basis by exact reduction cost. -/
theorem lot_acq_red_conservation (inv : List Lot) (u c : Int) :
    totalLotUnits ({ units := u, totalCost := c } :: inv) = u + totalLotUnits inv
    ∧ totalLotCost ({ units := u, totalCost := c } :: inv) = c + totalLotCost inv := by
  simp [totalLotUnits, totalLotCost]

/-! ## 3. INV-8a (OPT-2): Dense Integer-Indexed Engine Refinement Theorem -/

/-- Balance of account `a` computed from a posting list. -/
def acctBalance {Acct : Type} [DecidableEq Acct] (a : Acct) : List (Posting Acct) → Int
  | [] => 0
  | p :: ps => (if p.acct = a then p.amount else 0) + acctBalance a ps

/-- Translate postings through an interner `encode : Str → Nat`. -/
def encodePostings {Str : Type} (encode : Str → Nat) : List (Posting Str) → List (Posting Nat)
  | [] => []
  | p :: ps => { acct := encode p.acct, amount := p.amount } :: encodePostings encode ps

/-- INV-8a (OPT-2 Refinement Theorem):
    For ANY injective interner (`∀ x y, encode x = encode y → x = y`) and ANY
    arbitrarily long ledger, computing account balances in the dense `Nat`-indexed
    engine (`AcctId`) yields the EXACT same balance for every account as the
    string-keyed reference engine! -/
theorem dense_engine_refines_string_engine {Str : Type} [DecidableEq Str]
    (encode : Str → Nat)
    (hinj : ∀ x y, encode x = encode y → x = y)
    (a : Str) (ledger : List (Posting Str)) :
    acctBalance (encode a) (encodePostings encode ledger) = acctBalance a ledger := by
  induction ledger with
  | nil => rfl
  | cons p ps ih =>
    simp only [encodePostings, acctBalance, ih]
    have hiff : (encode p.acct = encode a) ↔ (p.acct = a) :=
      ⟨fun h => hinj p.acct a h, fun h => congrArg encode h⟩
    by_cases h : p.acct = a
    · simp [h]
    · have h' : encode p.acct ≠ encode a := fun hc => h (hiff.mp hc)
      simp [h, h']

/-! ## 4. INV-8b (OPT-4): Date-Checkpointed Incremental Evaluation Refinement -/

/-- A dated entry carrying a logical date and balance delta. -/
structure DatedEntry where
  day : Nat
  delta : Int
deriving Repr, DecidableEq

def evalAll : List DatedEntry → Int
  | [] => 0
  | e :: es => e.delta + evalAll es

def filterBefore (d : Nat) : List DatedEntry → List DatedEntry :=
  List.filter (fun e => decide (e.day < d))

def filterFrom (d : Nat) : List DatedEntry → List DatedEntry :=
  List.filter (fun e => decide (d ≤ e.day))

theorem evalAll_partition (d : Nat) (es : List DatedEntry) :
    evalAll es = evalAll (filterBefore d es) + evalAll (filterFrom d es) := by
  induction es with
  | nil => rfl
  | cons e rest ih =>
    by_cases h : e.day < d
    · have hge : ¬ (d ≤ e.day) := by omega
      simp [filterBefore, filterFrom, evalAll, h, hge, ih]
      omega
    · have hge : d ≤ e.day := by omega
      simp [filterBefore, filterFrom, evalAll, h, hge, ih]
      omega

/-- INV-8b (OPT-4 Incremental Checkpoint Soundness Theorem):
    If `old` and `new` agree on all entries strictly before `minDirtyDay`,
    then resuming from the saved checkpoint `evalAll (filterBefore minDirtyDay old)`
    and evaluating only `filterFrom minDirtyDay new` produces the EXACT same result
    as full from-scratch evaluation `evalAll new`! -/
theorem incremental_checkpoint_matches_full
    (minDirtyDay : Nat) (old new : List DatedEntry)
    (hprefix : filterBefore minDirtyDay old = filterBefore minDirtyDay new) :
    evalAll (filterBefore minDirtyDay old) + evalAll (filterFrom minDirtyDay new) =
    evalAll new := by
  rw [hprefix, ← evalAll_partition minDirtyDay new]

/-! ## 5. INV-7 & INV-10: Exact Decimal Fast-Path & Chained Pad Conservation -/

/-- INV-7a (Bit-Exact `pack_i128` / `unpack_i128` Roundtrip via `bv_decide`):
    Splitting any 128-bit word into low 64 bits and high 64 bits and reassembling
    recovers the exact original 128-bit value. -/
theorem pack_unpack_bv128 (x : BitVec 128) :
    ((x.extractLsb' 64 64).zeroExtend 128 <<< 64) ||| (x.extractLsb' 0 64).zeroExtend 128 = x := by
  bv_decide

/-- INV-7c (OPT-1 16-byte `Decimal` 119-bit Signed Mantissa + 7-bit Scale + Niche Tag via `bv_decide`):
    Models the exact bit-packing of `crates/pinto-decimal/src/lib.rs` (`pack_inline` / `unpack_inline`):
    - `lo : BitVec 64` holds bits `[0..63]` of signed 119-bit mantissa `m` (in `[-2^118, 2^118 - 1]`)
    - `meta : BitVec 64` holds `hi55 << 9 | biasedScale7 << 2 | 0b01`
    Proves:
    1. `meta ≠ 0` (so `NonZeroU64` niche for `Option<Decimal>` is ALWAYS preserved),
    2. `meta &&& 3 = 1` (`TAG_INLINE` never aliases `TAG_BIG = 3`),
    3. Unpacking `(lo, meta)` via arithmetic sign-extension recovers the exact `(m, biasedScale)`. -/
theorem pack_unpack_inline119 (m119 : BitVec 119) (biasedScale : BitVec 7) :
    let m128 : BitVec 128 := m119.signExtend 128
    let lo : BitVec 64 := m128.extractLsb' 0 64
    let hi55 : BitVec 64 := (m128.extractLsb' 64 55).zeroExtend 64
    let metaWord : BitVec 64 := (hi55 <<< 9) ||| (biasedScale.zeroExtend 64 <<< 2) ||| 1#64
    let unpackedScale : BitVec 7 := (metaWord >>> 2).extractLsb' 0 7
    let unpackedHi : BitVec 64 := BitVec.sshiftRight metaWord 9
    let unpackedM128 : BitVec 128 :=
      (unpackedHi.signExtend 128 <<< 64) ||| lo.zeroExtend 128
    metaWord ≠ 0#64 ∧ (metaWord &&& 3#64) = 1#64 ∧ unpackedScale = biasedScale ∧ unpackedM128 = m128 := by
  dsimp only
  bv_decide

/-- INV-7b (OPT-1 Exact `u64` Division Fast-Path Soundness):
    When `b > 0` and `a % b = 0`, integer division `a / b` satisfies `(a / b) * b = a`. -/
theorem exact_u64_div_sound (a b : Nat) (hdiv : a % b = 0) :
    (a / b) * b = a := by
  have h := Nat.div_add_mod a b
  rw [hdiv, Nat.add_zero] at h
  rw [Nat.mul_comm]
  exact h

/-- INV-10 (D-5 Chained Pad Conservation):
    Any pad transfer `(target +delta, source -delta)` is balanced and preserves
    global double-entry zero-sum across arbitrary fixed-point convergence passes. -/
theorem pad_transfer_balanced {Acct : Type} (target src : Acct) (delta : Int) :
    Balanced [{ acct := target, amount := delta }, { acct := src, amount := -delta }] := by
  simp [Balanced, txWeight]
  omega

end Pinto.Formal
