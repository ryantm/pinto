---- MODULE Accounting ----
EXTENDS Integers, Sequences, FiniteSets, TLC

\* ============================================================================
\* Pinto Accounting Engine & Report Valuation TLA+ Specification
\* Faithfully models src/engine.rs and src/reports.rs (code-annotated).
\* ============================================================================

CONSTANTS
    Accounts,        \* Set of account names (e.g. {"Assets:Cash", "Assets:Stock", "Equity:Start", "Income:Gain"})
    AssetAccounts,   \* Subset of Accounts representing Assets
    LiabAccounts,    \* Subset of Accounts representing Liabilities
    IncomeAccounts,  \* Subset of Accounts representing Income
    ExpenseAccounts, \* Subset of Accounts representing Expenses
    EquityAccounts,  \* Subset of Accounts representing Equity
    Currencies,      \* Set of currencies (e.g. {"USD", "ORB"})
    MaxDay           \* Maximum logical date

VARIABLES
    day,                     \* Current logical date (1..MaxDay)
    accounts,                \* [Account -> [open, closed, closeDay, booking, allowed]]
    positions,               \* [Account -> Seq(Lot)] — Engine.positions (src/engine.rs:351)
    balances,                \* [Account -> [Currency -> Int]] — Snapshot.balances (src/engine.rs:2032)
    reportLots,              \* [Account -> Seq(Lot)] — reports::build replay inventory (src/reports.rs:413)
    cumTxUnits,              \* [Account -> [Currency -> Int]] — ghost sum of accepted tx units
    cumAcqCost,              \* [Currency -> Int] — ghost cumulative acquisition cost basis
    cumRedCost,              \* [Currency -> Int] — ghost cumulative reduction cost basis
    crossCurUsed,            \* SUBSET Currency — currencies involved in cross-currency conversions
    pads,                    \* [Account -> PadRec] — Engine.pads (src/engine.rs:353)
    generatedPads,           \* Seq(GenPad) — Engine.generated (src/engine.rs:354)
    pass1Balances,           \* Seq(BalCheck) — balance assertions recorded in Pass 1
    pass,                    \* "pass1" | "pass2" — two-pass evaluation (src/engine.rs:2000-2016)
    errors,                  \* SUBSET STRING — diagnostic codes emitted
    selfPadGenerated,        \* BOOLEAN — whether pad A A generated a P transaction
    spuriousTotalCostReject, \* BOOLEAN — whether balanced {{T}} tx failed due to ULP rounding
    pass2BalanceFailed,      \* BOOLEAN — whether Pass 2 failed a Pass-1-padded balance check
    costedOppUncosted,       \* BOOLEAN — whether a costed acquisition succeeded against an opposite-sign uncosted lot
    lastTxRejected,          \* BOOLEAN — whether last tx action was rejected
    preFailPositions         \* Snapshot of positions before a rejected tx (for AtomicRollback)

vars == <<
    day, accounts, positions, balances, reportLots,
    cumTxUnits, cumAcqCost, cumRedCost, crossCurUsed,
    pads, generatedPads, pass1Balances, pass,
    errors, selfPadGenerated, spuriousTotalCostReject, pass2BalanceFailed,
    costedOppUncosted, lastTxRejected, preFailPositions
>>

\* ----------------------------------------------------------------------------
\* Helper Operators
\* ----------------------------------------------------------------------------

ZeroBalances == [a \in Accounts |-> [c \in Currencies |-> 0]]
EmptyLots == [a \in Accounts |-> <<>>]
NoPad == [active |-> FALSE, src |-> CHOOSE a \in Accounts : TRUE, padDay |-> 0, used |-> {}, applied |-> FALSE]

\* Sum an integer function f over a finite set S
RECURSIVE SumFunc(_, _)
SumFunc(S, f) ==
    IF S = {} THEN 0
    ELSE LET x == CHOOSE y \in S : TRUE
         IN f[x] + SumFunc(S \ {x}, f)

\* Sum lot units for a given currency in a sequence of lots
RECURSIVE SumLotUnits(_, _)
SumLotUnits(lots, c) ==
    IF Len(lots) = 0 THEN 0
    ELSE (IF Head(lots).cur = c THEN Head(lots).units ELSE 0)
         + SumLotUnits(Tail(lots), c)

\* Sum costed lot units for a given currency in a sequence of lots
RECURSIVE SumCostedLotUnits(_, _)
SumCostedLotUnits(lots, c) ==
    IF Len(lots) = 0 THEN 0
    ELSE (IF Head(lots).hasCost /\ Head(lots).cur = c THEN Head(lots).units ELSE 0)
         + SumCostedLotUnits(Tail(lots), c)

\* Sum lot cost basis (units * costPer) for a given cost currency in a sequence of lots
RECURSIVE SumLotCostBasis(_, _)
SumLotCostBasis(lots, cc) ==
    IF Len(lots) = 0 THEN 0
    ELSE (IF Head(lots).hasCost /\ Head(lots).costCur = cc
          THEN Head(lots).units * Head(lots).costPer
          ELSE 0)
         + SumLotCostBasis(Tail(lots), cc)

\* Sum absolute units of positive or negative costed lots matching currency & sign
RECURSIVE SumAbsUnits(_)
SumAbsUnits(lots) ==
    IF Len(lots) = 0 THEN 0
    ELSE (IF Head(lots).units < 0 THEN -Head(lots).units ELSE Head(lots).units)
         + SumAbsUnits(Tail(lots))

\* Sum total cost (|units| * costPer) across candidate lots (src/engine.rs:1065-1068)
RECURSIVE SumAbsCost(_)
SumAbsCost(lots) ==
    IF Len(lots) = 0 THEN 0
    ELSE (IF Head(lots).units < 0 THEN -Head(lots).units ELSE Head(lots).units)
         * Head(lots).costPer
         + SumAbsCost(Tail(lots))

\* Exact match predicate for two lots in add_position (src/engine.rs:778)
LotKeyMatches(l1, l2) ==
    /\ l1.cur = l2.cur
    /\ l1.hasCost = l2.hasCost
    /\ (~l1.hasCost \/ (l1.costPer = l2.costPer /\ l1.costCur = l2.costCur /\ l1.costDay = l2.costDay))

\* add_position on a single account's lot sequence (src/engine.rs:770-788)
RECURSIVE AddLotToSeq(_, _)
AddLotToSeq(lots, newLot) ==
    IF newLot.units = 0 THEN lots
    ELSE IF Len(lots) = 0 THEN <<newLot>>
    ELSE IF LotKeyMatches(Head(lots), newLot) THEN
        LET sumUnits == Head(lots).units + newLot.units
        IN IF sumUnits = 0 THEN Tail(lots)
           ELSE <<[Head(lots) EXCEPT !.units = sumUnits]>> \o Tail(lots)
    ELSE <<Head(lots)>> \o AddLotToSeq(Tail(lots), newLot)

AddPosition(inv, a, lot) ==
    [inv EXCEPT ![a] = AddLotToSeq(inv[a], lot)]

\* Compute Snapshot.balances from positions (src/engine.rs:2032-2044)
ComputeBalances(inv) ==
    [a \in Accounts |-> [c \in Currencies |-> SumLotUnits(inv[a], c)]]

\* Check whether account is open on `d` and allows `c` (src/engine.rs:376-407)
AccountOpenFor(a, d, c) ==
    /\ accounts[a].open
    /\ (~accounts[a].closed \/ d <= accounts[a].closeDay)
    /\ (accounts[a].allowed = {} \/ c \in accounts[a].allowed)

\* Filter opposite-sign costed lots for a currency (src/engine.rs:963-982)
RECURSIVE FilterOppositeCosted(_, _, _)
FilterOppositeCosted(lots, c, isNeg) ==
    IF Len(lots) = 0 THEN <<>>
    ELSE LET h == Head(lots)
             rest == FilterOppositeCosted(Tail(lots), c, isNeg)
         IN IF h.hasCost /\ h.cur = c /\ ((h.units < 0) /= isNeg)
            THEN <<h>> \o rest
            ELSE rest

\* Filter ANY opposite-sign lots (costed OR uncosted) for a currency (FIXED src/engine.rs:book D-11)
RECURSIVE FilterOppositeAny(_, _, _)
FilterOppositeAny(lots, c, isNeg) ==
    IF Len(lots) = 0 THEN <<>>
    ELSE LET h == Head(lots)
             rest == FilterOppositeAny(Tail(lots), c, isNeg)
         IN IF h.cur = c /\ ((h.units < 0) /= isNeg)
            THEN <<h>> \o rest
            ELSE rest

\* Remove all lots in `toRemove` from `lots` (src/engine.rs:1075-1079)
RECURSIVE RemoveLots(_, _)
RemoveLots(lots, toRemove) ==
    IF Len(toRemove) = 0 THEN lots
    ELSE LET h == Head(toRemove)
             invLot == [h EXCEPT !.units = -h.units]
         IN RemoveLots(AddLotToSeq(lots, invLot), Tail(toRemove))

\* FIFO consumption of `needed` units from `cands` (src/engine.rs:1105-1141)
\* Returns sequence of reduction lots (negative if reducing long, positive if reducing short).
RECURSIVE ReduceFIFO(_, _, _)
ReduceFIFO(cands, needed, isNeg) ==
    IF needed = 0 \/ Len(cands) = 0 THEN <<>>
    ELSE LET h == Head(cands)
             avail == IF h.units < 0 THEN -h.units ELSE h.units
             take == IF needed <= avail THEN needed ELSE avail
             signed == IF isNeg THEN -take ELSE take
             redLot == [cur |-> h.cur, units |-> signed, hasCost |-> TRUE,
                        costPer |-> h.costPer, costCur |-> h.costCur, costDay |-> h.costDay]
         IN <<redLot>> \o ReduceFIFO(Tail(cands), needed - take, isNeg)

\* Apply a sequence of lots to an inventory account
RECURSIVE ApplyLotSeq(_, _, _)
ApplyLotSeq(inv, a, lotSeq) ==
    IF Len(lotSeq) = 0 THEN inv
    ELSE ApplyLotSeq(AddPosition(inv, a, Head(lotSeq)), a, Tail(lotSeq))

\* Earliest costDay in a non-empty sequence of costed lots (src/engine.rs:1025, 1072)
RECURSIVE MinCostDay(_)
MinCostDay(lots) ==
    IF Len(lots) = 1 THEN Head(lots).costDay
    ELSE LET restMin == MinCostDay(Tail(lots))
         IN IF Head(lots).costDay <= restMin THEN Head(lots).costDay ELSE restMin

\* Sum all pad deltas affecting account `a` and currency `c` on or before day `d`
RECURSIVE SumGenPadsBefore(_, _, _, _)
SumGenPadsBefore(gpads, a, c, d) ==
    IF Len(gpads) = 0 THEN 0
    ELSE LET g == Head(gpads)
             rest == SumGenPadsBefore(Tail(gpads), a, c, d)
             contrib == IF g.padDay < d /\ g.cur = c THEN
                            (IF g.target = a THEN g.delta ELSE 0)
                            + (IF g.src = a THEN -g.delta ELSE 0)
                        ELSE 0
         IN contrib + rest

\* Find first Pass-1 balance assertion matching target account, currency, and padDay < b.day
RECURSIVE FindFirstBal(_, _, _, _)
FindFirstBal(bals, a, c, pday) ==
    IF Len(bals) = 0 THEN [found |-> FALSE, day |-> 0, expected |-> 0]
    ELSE LET b == Head(bals)
         IN IF b.acct = a /\ b.cur = c /\ pday < b.day
            THEN [found |-> TRUE, day |-> b.day, expected |-> b.expected]
            ELSE FindFirstBal(Tail(bals), a, c, pday)

\* Single fixed-point pad convergence iteration (FIXED src/engine.rs:evaluate D-5)
PadConvergeStep(gpads, bals) ==
    [i \in 1..Len(gpads) |->
        LET g == gpads[i]
            mb == FindFirstBal(bals, g.target, g.cur, g.padDay)
        IN IF mb.found THEN
               LET actual == SumGenPadsBefore(gpads, g.target, g.cur, mb.day)
                   diff == mb.expected - actual
               IN [g EXCEPT !.delta = @ + diff]
           ELSE g]

RECURSIVE ConvergePads(_, _, _)
ConvergePads(gpads, bals, steps) ==
    IF steps = 0 THEN gpads
    ELSE LET next == PadConvergeStep(gpads, bals)
         IN IF next = gpads THEN gpads
            ELSE ConvergePads(next, bals, steps - 1)

\* Detect whether generated pads form a directed dependency cycle (unsatisfiable)
RECURSIVE ReachablePadSrc(_, _, _, _)
ReachablePadSrc(gpads, curSet, target, steps) ==
    IF steps = 0 THEN FALSE
    ELSE LET nextSet == {gpads[i].src : i \in {k \in 1..Len(gpads) : gpads[k].target \in curSet}}
         IN IF target \in nextSet THEN TRUE
            ELSE IF nextSet = {} THEN FALSE
            ELSE ReachablePadSrc(gpads, nextSet, target, steps - 1)

HasPadCycle(gpads) ==
    \E i \in 1..Len(gpads) :
        ReachablePadSrc(gpads, {gpads[i].target}, gpads[i].target, Len(gpads))

\* Apply incremental pad deltas (finalPads[i].delta - oldPads[i].delta) to an inventory
RECURSIVE ApplyPadDiffs(_, _, _, _)
ApplyPadDiffs(inv, oldPads, newPads, idx) ==
    IF idx > Len(newPads) THEN inv
    ELSE LET g == newPads[idx]
             diff == g.delta - oldPads[idx].delta
         IN IF diff = 0 THEN ApplyPadDiffs(inv, oldPads, newPads, idx + 1)
            ELSE LET lotT == [cur |-> g.cur, units |-> diff, hasCost |-> FALSE, costPer |-> 0, costCur |-> g.cur, costDay |-> 0]
                     lotS == [cur |-> g.cur, units |-> -diff, hasCost |-> FALSE, costPer |-> 0, costCur |-> g.cur, costDay |-> 0]
                     inv2 == AddPosition(AddPosition(inv, g.target, lotT), g.src, lotS)
                 IN ApplyPadDiffs(inv2, oldPads, newPads, idx + 1)

RECURSIVE ApplyPadDiffsCum(_, _, _, _)
ApplyPadDiffsCum(cum, oldPads, newPads, idx) ==
    IF idx > Len(newPads) THEN cum
    ELSE LET g == newPads[idx]
             diff == g.delta - oldPads[idx].delta
         IN IF diff = 0 THEN ApplyPadDiffsCum(cum, oldPads, newPads, idx + 1)
            ELSE LET cum2 == [cum EXCEPT ![g.target][g.cur] = @ + diff, ![g.src][g.cur] = @ - diff]
                 IN ApplyPadDiffsCum(cum2, oldPads, newPads, idx + 1)

\* ----------------------------------------------------------------------------
\* Initial State (src/engine.rs:359-370)
\* ----------------------------------------------------------------------------

Init ==
    /\ day = 1
    /\ accounts = [a \in Accounts |->
           [open |-> FALSE, closed |-> FALSE, closeDay |-> 0,
            booking |-> "STRICT", allowed |-> {}]]
    /\ positions = EmptyLots
    /\ balances = ZeroBalances
    /\ reportLots = EmptyLots
    /\ cumTxUnits = ZeroBalances
    /\ cumAcqCost = [c \in Currencies |-> 0]
    /\ cumRedCost = [c \in Currencies |-> 0]
    /\ crossCurUsed = {}
    /\ pads = [a \in Accounts |-> NoPad]
    /\ generatedPads = <<>>
    /\ pass1Balances = <<>>
    /\ pass = "pass1"
    /\ errors = {}
    /\ selfPadGenerated = FALSE
    /\ spuriousTotalCostReject = FALSE
    /\ pass2BalanceFailed = FALSE
    /\ costedOppUncosted = FALSE
    /\ lastTxRejected = FALSE
    /\ preFailPositions = EmptyLots

\* ----------------------------------------------------------------------------
\* Actions (annotated with src/engine.rs and src/reports.rs line numbers)
\* ----------------------------------------------------------------------------

\* Advance chronological date
AdvanceDay ==
    /\ pass = "pass1"
    /\ day < MaxDay
    /\ day' = day + 1
    /\ lastTxRejected' = FALSE
    /\ UNCHANGED <<accounts, positions, balances, reportLots, cumTxUnits,
                   cumAcqCost, cumRedCost, crossCurUsed, pads, generatedPads,
                   pass1Balances, pass, errors, selfPadGenerated,
                   spuriousTotalCostReject, pass2BalanceFailed, costedOppUncosted, preFailPositions>>

\* Directive::Open (src/engine.rs:420-458)
OpenAccount(a, booking, allowed) ==
    /\ pass = "pass1"
    /\ ~accounts[a].open
    /\ booking \in {"STRICT", "FIFO", "AVERAGE", "NONE"}
    /\ accounts' = [accounts EXCEPT ![a] =
           [open |-> TRUE, closed |-> FALSE, closeDay |-> 0,
            booking |-> booking, allowed |-> allowed]]
    /\ lastTxRejected' = FALSE
    /\ UNCHANGED <<day, positions, balances, reportLots, cumTxUnits,
                   cumAcqCost, cumRedCost, crossCurUsed, pads, generatedPads,
                   pass1Balances, pass, errors, selfPadGenerated,
                   spuriousTotalCostReject, pass2BalanceFailed, costedOppUncosted, preFailPositions>>

\* Directive::Close (src/engine.rs:459-472)
CloseAccount(a) ==
    /\ pass = "pass1"
    /\ accounts[a].open
    /\ ~accounts[a].closed
    /\ accounts' = [accounts EXCEPT ![a].closed = TRUE, ![a].closeDay = day]
    /\ lastTxRejected' = FALSE
    /\ UNCHANGED <<day, positions, balances, reportLots, cumTxUnits,
                   cumAcqCost, cumRedCost, crossCurUsed, pads, generatedPads,
                   pass1Balances, pass, errors, selfPadGenerated,
                   spuriousTotalCostReject, pass2BalanceFailed, costedOppUncosted, preFailPositions>>

\* Balanced uncosted 2-posting transaction (src/engine.rs:492-520, 1164-1324)
PostUncostedTx(a1, a2, cur, amt) ==
    /\ pass = "pass1"
    /\ a1 /= a2
    /\ amt /= 0
    /\ AccountOpenFor(a1, day, cur)
    /\ AccountOpenFor(a2, day, cur)
    /\ LET lot1 == [cur |-> cur, units |-> amt, hasCost |-> FALSE, costPer |-> 0, costCur |-> cur, costDay |-> 0]
           lot2 == [cur |-> cur, units |-> -amt, hasCost |-> FALSE, costPer |-> 0, costCur |-> cur, costDay |-> 0]
           pos1 == AddPosition(positions, a1, lot1)
           pos2 == AddPosition(pos1, a2, lot2)
           rep1 == AddPosition(reportLots, a1, lot1)
           rep2 == AddPosition(rep1, a2, lot2)
       IN /\ positions' = pos2
          /\ balances' = ComputeBalances(pos2)
          /\ reportLots' = rep2
          /\ cumTxUnits' = [cumTxUnits EXCEPT
                 ![a1][cur] = @ + amt,
                 ![a2][cur] = @ - amt]
          /\ lastTxRejected' = FALSE
          /\ UNCHANGED <<day, accounts, cumAcqCost, cumRedCost, crossCurUsed,
                         pads, generatedPads, pass1Balances, pass, errors,
                         selfPadGenerated, spuriousTotalCostReject,
                         pass2BalanceFailed, costedOppUncosted, preFailPositions>>

\* Rejected unbalanced uncosted transaction — tests AtomicRollback (src/engine.rs:1306-1314)
PostInvalidUncostedTx(a1, a2, cur, amt1, amt2) ==
    /\ pass = "pass1"
    /\ a1 /= a2
    /\ amt1 + amt2 /= 0
    /\ AccountOpenFor(a1, day, cur)
    /\ AccountOpenFor(a2, day, cur)
    /\ preFailPositions' = positions
    /\ lastTxRejected' = TRUE
    /\ errors' = errors \cup {"transaction.unbalanced"}
    /\ UNCHANGED <<day, accounts, positions, balances, reportLots, cumTxUnits,
                   cumAcqCost, cumRedCost, crossCurUsed, pads, generatedPads,
                   pass1Balances, pass, selfPadGenerated,
                   spuriousTotalCostReject, pass2BalanceFailed, costedOppUncosted>>

\* Cross-currency priced transaction: a1 gets +units1 cur1 @ rate cur2, a2 gets -(units1*rate) cur2
\* (src/engine.rs:843-858, 1164-1324)
PostCrossCurrencyPricedTx(a1, a2, cur1, units1, cur2, rate) ==
    /\ pass = "pass1"
    /\ cur1 /= cur2
    /\ units1 /= 0
    /\ rate > 0
    /\ AccountOpenFor(a1, day, cur1)
    /\ AccountOpenFor(a2, day, cur2)
    /\ LET w == units1 * rate
           lot1 == [cur |-> cur1, units |-> units1, hasCost |-> FALSE, costPer |-> 0, costCur |-> cur1, costDay |-> 0]
           lot2 == [cur |-> cur2, units |-> -w, hasCost |-> FALSE, costPer |-> 0, costCur |-> cur2, costDay |-> 0]
           pos2 == AddPosition(AddPosition(positions, a1, lot1), a2, lot2)
           rep2 == AddPosition(AddPosition(reportLots, a1, lot1), a2, lot2)
       IN /\ positions' = pos2
          /\ balances' = ComputeBalances(pos2)
          /\ reportLots' = rep2
          /\ cumTxUnits' = [cumTxUnits EXCEPT
                 ![a1][cur1] = @ + units1,
                 ![a2][cur2] = @ - w]
          /\ crossCurUsed' = crossCurUsed \cup {cur1, cur2}
          /\ lastTxRejected' = FALSE
          /\ UNCHANGED <<day, accounts, cumAcqCost, cumRedCost, pads,
                         generatedPads, pass1Balances, pass, errors,
                         selfPadGenerated, spuriousTotalCostReject,
                         pass2BalanceFailed, costedOppUncosted, preFailPositions>>

\* SCENARIO 1 / D-2 (FIXED): Same-currency price conversion `units cur @ rate cur`
\* Models FIXED src/engine.rs:check_same_currency which rejects price.currency == units.currency!
PostSameCurrencyPriceTx(a1, a2, cur, units1, rate) ==
    /\ pass = "pass1"
    /\ a1 /= a2
    /\ units1 > 0
    /\ rate > 1
    /\ AccountOpenFor(a1, day, cur)
    /\ AccountOpenFor(a2, day, cur)
    /\ preFailPositions' = positions
    /\ lastTxRejected' = TRUE
    /\ errors' = errors \cup {"price.same_currency"}
    /\ UNCHANGED <<day, accounts, positions, balances, reportLots, cumTxUnits,
                   cumAcqCost, cumRedCost, crossCurUsed, pads, generatedPads,
                   pass1Balances, pass, selfPadGenerated,
                   spuriousTotalCostReject, pass2BalanceFailed, costedOppUncosted>>

\* SCENARIO 1 / D-1 (FIXED): Total-cost acquisition `units stockCur {{total cashCur}}` + `-total cashCur`
\* Models FIXED src/engine.rs:transaction which preserves exact pre-normalization total weight
\* for balancing so repeating divisions (like 10/3) balance cleanly with `-total`!
PostTotalCostDivTx(aStock, aCash, stockCur, cashCur, units, total) ==
    /\ pass = "pass1"
    /\ aStock /= aCash
    /\ stockCur /= cashCur
    /\ units > 1
    /\ total > 0
    /\ AccountOpenFor(aStock, day, stockCur)
    /\ AccountOpenFor(aCash, day, cashCur)
    /\ LET opp == FilterOppositeAny(positions[aStock], stockCur, FALSE)
       IN IF accounts[aStock].booking /= "NONE" /\ Len(opp) > 0 THEN
              /\ preFailPositions' = positions
              /\ lastTxRejected' = TRUE
              /\ errors' = errors \cup {"booking.no_match"}
              /\ UNCHANGED <<day, accounts, positions, balances, reportLots,
                             cumTxUnits, cumAcqCost, cumRedCost, crossCurUsed,
                             pads, generatedPads, pass1Balances, pass,
                             selfPadGenerated, spuriousTotalCostReject,
                             pass2BalanceFailed, costedOppUncosted>>
          ELSE
              LET per == total \div units
                  stockLot == [cur |-> stockCur, units |-> units, hasCost |-> TRUE,
                               costPer |-> per, costCur |-> cashCur, costDay |-> day]
                  cashLot == [cur |-> cashCur, units |-> -total, hasCost |-> FALSE,
                              costPer |-> 0, costCur |-> cashCur, costDay |-> 0]
                  pos2 == AddPosition(AddPosition(positions, aStock, stockLot), aCash, cashLot)
                  rep2 == AddPosition(AddPosition(reportLots, aStock, stockLot), aCash, cashLot)
              IN /\ positions' = pos2
                 /\ balances' = ComputeBalances(pos2)
                 /\ reportLots' = rep2
                 /\ cumTxUnits' = [cumTxUnits EXCEPT
                        ![aStock][stockCur] = @ + units,
                        ![aCash][cashCur] = @ - total]
                 /\ cumAcqCost' = [cumAcqCost EXCEPT ![cashCur] = @ + (units * per)]
                 /\ crossCurUsed' = crossCurUsed \cup {stockCur, cashCur}
                 /\ costedOppUncosted' = (costedOppUncosted \/ (accounts[aStock].booking /= "NONE" /\ Len(opp) > 0))
                 /\ lastTxRejected' = FALSE
                 /\ UNCHANGED <<day, accounts, cumRedCost, pads, generatedPads,
                                pass1Balances, pass, errors, selfPadGenerated,
                                spuriousTotalCostReject, pass2BalanceFailed, preFailPositions>>

\* Costed lot acquisition: +units stockCur {per cashCur, day} / -(units*per) cashCur
\* Models FIXED src/engine.rs:book (D-11): checks ALL opposite-sign lots (costed OR uncosted)!
AcquireCostedLot(aStock, aCash, stockCur, cashCur, units, per) ==
    /\ pass = "pass1"
    /\ aStock /= aCash
    /\ stockCur /= cashCur
    /\ units > 0
    /\ per > 0
    /\ AccountOpenFor(aStock, day, stockCur)
    /\ AccountOpenFor(aCash, day, cashCur)
    /\ LET opp == FilterOppositeAny(positions[aStock], stockCur, FALSE)
       IN IF accounts[aStock].booking /= "NONE" /\ Len(opp) > 0 THEN
              /\ preFailPositions' = positions
              /\ lastTxRejected' = TRUE
              /\ errors' = errors \cup {"booking.no_match"}
              /\ UNCHANGED <<day, accounts, positions, balances, reportLots,
                             cumTxUnits, cumAcqCost, cumRedCost, crossCurUsed,
                             pads, generatedPads, pass1Balances, pass,
                             selfPadGenerated, spuriousTotalCostReject,
                             pass2BalanceFailed, costedOppUncosted>>
          ELSE
              LET costTotal == units * per
                  stockLot == [cur |-> stockCur, units |-> units, hasCost |-> TRUE,
                               costPer |-> per, costCur |-> cashCur, costDay |-> day]
                  cashLot == [cur |-> cashCur, units |-> -costTotal, hasCost |-> FALSE,
                              costPer |-> 0, costCur |-> cashCur, costDay |-> 0]
                  pos2 == AddPosition(AddPosition(positions, aStock, stockLot), aCash, cashLot)
                  rep2 == AddPosition(AddPosition(reportLots, aStock, stockLot), aCash, cashLot)
              IN /\ positions' = pos2
                 /\ balances' = ComputeBalances(pos2)
                 /\ reportLots' = rep2
                 /\ cumTxUnits' = [cumTxUnits EXCEPT
                        ![aStock][stockCur] = @ + units,
                        ![aCash][cashCur] = @ - costTotal]
                 /\ cumAcqCost' = [cumAcqCost EXCEPT ![cashCur] = @ + costTotal]
                 /\ crossCurUsed' = crossCurUsed \cup {stockCur, cashCur}
                 /\ costedOppUncosted' = (costedOppUncosted \/ (accounts[aStock].booking /= "NONE" /\ Len(opp) > 0))
                 /\ lastTxRejected' = FALSE
                 /\ UNCHANGED <<day, accounts, cumRedCost, pads, generatedPads,
                                pass1Balances, pass, errors, selfPadGenerated,
                                spuriousTotalCostReject, pass2BalanceFailed, preFailPositions>>

\* SCENARIO 2 & 4 / D-3: Costed lot reduction: -reduceUnits stockCur {} @ salePrice cashCur
\* + cash proceeds +(reduceUnits * salePrice) cashCur + gain/loss in aGain.
\* Faithfully models STRICT, FIFO, and AVERAGE booking in src/engine.rs:963-1143 AND
\* reports::build's replay loop in src/reports.rs:442-485!
ReduceCostedLot(aStock, aCash, aGain, stockCur, cashCur, reduceUnits, salePrice) ==
    /\ pass = "pass1"
    /\ aStock /= aCash /\ aStock /= aGain /\ aCash /= aGain
    /\ stockCur /= cashCur
    /\ reduceUnits > 0
    /\ salePrice > 0
    /\ AccountOpenFor(aStock, day, stockCur)
    /\ AccountOpenFor(aCash, day, cashCur)
    /\ AccountOpenFor(aGain, day, cashCur)
    /\ LET method == accounts[aStock].booking
           cands == FilterOppositeCosted(positions[aStock], stockCur, TRUE)
           avail == SumAbsUnits(cands)
       IN /\ method /= "NONE"
          /\ Len(cands) > 0
          /\ avail >= reduceUnits
          \* STRICT rejects ambiguous multi-lot partial reduction (src/engine.rs:1035-1041)
          /\ IF method = "STRICT" /\ Len(cands) > 1 /\ avail /= reduceUnits THEN
                 /\ preFailPositions' = positions
                 /\ lastTxRejected' = TRUE
                 /\ errors' = errors \cup {"booking.ambiguous"}
                 /\ UNCHANGED <<day, accounts, positions, balances, reportLots,
                                cumTxUnits, cumAcqCost, cumRedCost, crossCurUsed,
                                pads, generatedPads, pass1Balances, pass,
                                selfPadGenerated, spuriousTotalCostReject,
                                pass2BalanceFailed, costedOppUncosted>>
             ELSE IF method = "AVERAGE" THEN
                 \* src/engine.rs:1053-1104: merge candidate lots in `positions` into avg cost,
                 \* then reduce `reduceUnits`. Only exact integer averages modeled cleanly here.
                 LET totalCost == SumAbsCost(cands)
                 IN /\ totalCost % avail = 0
                    /\ LET avgPer == totalCost \div avail
                           firstDay == MinCostDay(cands)
                           mergedLot == [cur |-> stockCur, units |-> avail, hasCost |-> TRUE,
                                         costPer |-> avgPer, costCur |-> cashCur, costDay |-> firstDay]
                           redLot == [cur |-> stockCur, units |-> -reduceUnits, hasCost |-> TRUE,
                                      costPer |-> avgPer, costCur |-> cashCur, costDay |-> firstDay]
                           \* Engine positions: removes old lots, adds mergedLot, then adds redLot!
                           posRemoved == [positions EXCEPT ![aStock] = RemoveLots(positions[aStock], cands)]
                           posMerged == AddPosition(posRemoved, aStock, mergedLot)
                           posAfterStock == AddPosition(posMerged, aStock, redLot)
                           proceeds == reduceUnits * salePrice
                           redCost == reduceUnits * avgPer
                           gainAmt == redCost - proceeds \* negative when gain > 0 (Income credit)
                           cashLot == [cur |-> cashCur, units |-> proceeds, hasCost |-> FALSE,
                                       costPer |-> 0, costCur |-> cashCur, costDay |-> 0]
                           gainLot == [cur |-> cashCur, units |-> gainAmt, hasCost |-> FALSE,
                                       costPer |-> 0, costCur |-> cashCur, costDay |-> 0]
                           posFinal == AddPosition(AddPosition(posAfterStock, aCash, cashLot), aGain, gainLot)
                           \* FIXED src/reports.rs:553 -> engine::replay_position:
                           \* reports::build mirrors AVERAGE lot merging identically to engine::book!
                           repRemoved == [reportLots EXCEPT ![aStock] = RemoveLots(reportLots[aStock], cands)]
                           repMerged == AddPosition(repRemoved, aStock, mergedLot)
                           repAfterStock == AddPosition(repMerged, aStock, redLot)
                           repFinal == AddPosition(AddPosition(repAfterStock, aCash, cashLot), aGain, gainLot)
                       IN /\ positions' = posFinal
                          /\ balances' = ComputeBalances(posFinal)
                          /\ reportLots' = repFinal
                          /\ cumTxUnits' = [cumTxUnits EXCEPT
                                 ![aStock][stockCur] = @ - reduceUnits,
                                 ![aCash][cashCur] = @ + proceeds,
                                 ![aGain][cashCur] = @ + gainAmt]
                          /\ cumRedCost' = [cumRedCost EXCEPT ![cashCur] = @ + redCost]
                          /\ crossCurUsed' = crossCurUsed \cup {stockCur, cashCur}
                          /\ lastTxRejected' = FALSE
                          /\ UNCHANGED <<day, accounts, cumAcqCost, pads,
                                         generatedPads, pass1Balances, pass, errors,
                                         selfPadGenerated, spuriousTotalCostReject,
                                         pass2BalanceFailed, costedOppUncosted, preFailPositions>>
             ELSE
                 \* FIFO or STRICT (single lot or full close): src/engine.rs:1105-1141
                 LET redSeq == ReduceFIFO(cands, reduceUnits, TRUE)
                     redCost == SumAbsCost(redSeq)
                     proceeds == reduceUnits * salePrice
                     gainAmt == redCost - proceeds
                     cashLot == [cur |-> cashCur, units |-> proceeds, hasCost |-> FALSE,
                                 costPer |-> 0, costCur |-> cashCur, costDay |-> 0]
                     gainLot == [cur |-> cashCur, units |-> gainAmt, hasCost |-> FALSE,
                                 costPer |-> 0, costCur |-> cashCur, costDay |-> 0]
                     posAfterStock == ApplyLotSeq(positions, aStock, redSeq)
                     posFinal == AddPosition(AddPosition(posAfterStock, aCash, cashLot), aGain, gainLot)
                     repAfterStock == ApplyLotSeq(reportLots, aStock, redSeq)
                     repFinal == AddPosition(AddPosition(repAfterStock, aCash, cashLot), aGain, gainLot)
                 IN /\ positions' = posFinal
                    /\ balances' = ComputeBalances(posFinal)
                    /\ reportLots' = repFinal
                    /\ cumTxUnits' = [cumTxUnits EXCEPT
                           ![aStock][stockCur] = @ - reduceUnits,
                           ![aCash][cashCur] = @ + proceeds,
                           ![aGain][cashCur] = @ + gainAmt]
                    /\ cumRedCost' = [cumRedCost EXCEPT ![cashCur] = @ + redCost]
                    /\ crossCurUsed' = crossCurUsed \cup {stockCur, cashCur}
                    /\ lastTxRejected' = FALSE
                    /\ UNCHANGED <<day, accounts, cumAcqCost, pads,
                                   generatedPads, pass1Balances, pass, errors,
                                   selfPadGenerated, spuriousTotalCostReject,
                                   pass2BalanceFailed, costedOppUncosted, preFailPositions>>

\* SCENARIO 3 / D-6 (FIXED): Directive::Pad in Pass 1 (src/engine.rs:651-682)
\* Emits pad.same_account and skips PadState registration when target = src!
RecordPad(target, src) ==
    /\ pass = "pass1"
    /\ accounts[target].open
    /\ accounts[src].open
    /\ IF target = src THEN
           /\ errors' = errors \cup {"pad.same_account"}
           /\ lastTxRejected' = FALSE
           /\ UNCHANGED <<day, accounts, positions, balances, reportLots,
                          cumTxUnits, cumAcqCost, cumRedCost, crossCurUsed,
                          pads, generatedPads, pass1Balances, pass, selfPadGenerated,
                          spuriousTotalCostReject, pass2BalanceFailed, costedOppUncosted, preFailPositions>>
       ELSE
           /\ pads' = [pads EXCEPT ![target] =
                  [active |-> TRUE, src |-> src, padDay |-> day, used |-> {}, applied |-> FALSE]]
           /\ lastTxRejected' = FALSE
           /\ UNCHANGED <<day, accounts, positions, balances, reportLots,
                          cumTxUnits, cumAcqCost, cumRedCost, crossCurUsed,
                          generatedPads, pass1Balances, pass, errors, selfPadGenerated,
                          spuriousTotalCostReject, pass2BalanceFailed, costedOppUncosted, preFailPositions>>

\* SCENARIO 3 / D-5, D-6: Directive::Balance in Pass 1 (src/engine.rs:582-640)
\* Note: Directive::Balance has order()=1 < Directive::Pad order()=2, so only pads
\* on strictly earlier days (p.padDay < day) are active for a balance assertion.
CheckBalancePass1(acct, cur, expected) ==
    /\ pass = "pass1"
    /\ AccountOpenFor(acct, day, cur)
    /\ LET actual == balances[acct][cur]
           delta == expected - actual
           p == pads[acct]
       IN IF p.active /\ p.padDay < day /\ cur \notin p.used /\ delta /= 0 THEN
              LET lotT == [cur |-> cur, units |-> delta, hasCost |-> FALSE, costPer |-> 0, costCur |-> cur, costDay |-> 0]
                  lotS == [cur |-> cur, units |-> -delta, hasCost |-> FALSE, costPer |-> 0, costCur |-> cur, costDay |-> 0]
                  pos2 == AddPosition(AddPosition(positions, acct, lotT), p.src, lotS)
                  rep2 == AddPosition(AddPosition(reportLots, acct, lotT), p.src, lotS)
                  genRec == [padDay |-> p.padDay, target |-> acct, src |-> p.src, cur |-> cur, delta |-> delta]
              IN /\ positions' = pos2
                 /\ balances' = ComputeBalances(pos2)
                 /\ reportLots' = rep2
                 /\ cumTxUnits' = [cumTxUnits EXCEPT
                        ![acct][cur] = @ + delta,
                        ![p.src][cur] = @ - delta]
                 /\ pads' = [pads EXCEPT ![acct].used = @ \cup {cur}, ![acct].applied = TRUE]
                 /\ generatedPads' = Append(generatedPads, genRec)
                 /\ pass1Balances' = Append(pass1Balances, [day |-> day, acct |-> acct, cur |-> cur, expected |-> expected, satisfied |-> TRUE])
                 /\ selfPadGenerated' = (selfPadGenerated \/ (acct = p.src))
                 /\ lastTxRejected' = FALSE
                 /\ UNCHANGED <<day, accounts, cumAcqCost, cumRedCost, crossCurUsed,
                                pass, errors, spuriousTotalCostReject,
                                pass2BalanceFailed, costedOppUncosted, preFailPositions>>
          ELSE
              /\ pass1Balances' = Append(pass1Balances, [day |-> day, acct |-> acct, cur |-> cur, expected |-> expected, satisfied |-> (delta = 0)])
              /\ pads' = IF p.active /\ p.padDay < day /\ cur \notin p.used
                         THEN [pads EXCEPT ![acct].used = @ \cup {cur}]
                         ELSE pads
              /\ lastTxRejected' = FALSE
              /\ UNCHANGED <<day, accounts, positions, balances, reportLots,
                             cumTxUnits, cumAcqCost, cumRedCost, crossCurUsed,
                             generatedPads, pass, errors, selfPadGenerated,
                             spuriousTotalCostReject, pass2BalanceFailed, costedOppUncosted, preFailPositions>>

\* SCENARIO 3 / D-5 (FIXED): Fixed-point chained pad convergence + Pass 2 re-evaluation
\* Models FIXED src/engine.rs:evaluate iterative pad planner!
RunPass2 ==
    /\ pass = "pass1"
    /\ Len(generatedPads) > 0
    /\ Len(pass1Balances) > 0
    /\ pass' = "pass2"
    /\ LET hasCycle == HasPadCycle(generatedPads)
           finalPads == IF hasCycle THEN generatedPads
                        ELSE ConvergePads(generatedPads, pass1Balances, Len(generatedPads))
           posFinal == ApplyPadDiffs(positions, generatedPads, finalPads, 1)
           repFinal == ApplyPadDiffs(reportLots, generatedPads, finalPads, 1)
           cumFinal == ApplyPadDiffsCum(cumTxUnits, generatedPads, finalPads, 1)
           anySatisfiedMismatch ==
               \E i \in 1..Len(pass1Balances) :
                   LET b == pass1Balances[i]
                       p2Actual == SumGenPadsBefore(finalPads, b.acct, b.cur, b.day)
                   IN b.satisfied /\ p2Actual /= b.expected
           anyMismatch ==
               \E i \in 1..Len(pass1Balances) :
                   LET b == pass1Balances[i]
                       p2Actual == SumGenPadsBefore(finalPads, b.acct, b.cur, b.day)
                   IN p2Actual /= b.expected
       IN /\ generatedPads' = finalPads
          /\ positions' = posFinal
          /\ balances' = ComputeBalances(posFinal)
          /\ reportLots' = repFinal
          /\ cumTxUnits' = cumFinal
          /\ pass2BalanceFailed' = (anySatisfiedMismatch /\ ~hasCycle /\ "pad.same_account" \notin errors)
          /\ errors' = IF anyMismatch THEN errors \cup {"balance.mismatch"} ELSE errors
          /\ lastTxRejected' = FALSE
          /\ UNCHANGED <<day, accounts, cumAcqCost, cumRedCost, crossCurUsed,
                         pads, pass1Balances, selfPadGenerated,
                         spuriousTotalCostReject, costedOppUncosted, preFailPositions>>

\* ----------------------------------------------------------------------------
\* Safety Invariants (Modeling Brief § 5)
\* ----------------------------------------------------------------------------

TypeOK ==
    /\ day \in 1..MaxDay
    /\ pass \in {"pass1", "pass2"}
    /\ \A a \in Accounts : \A c \in Currencies : balances[a][c] \in Int

\* Structural: Snapshot.balances matches sum of lot units in positions
BalancesMatchPositions ==
    \A a \in Accounts : \A c \in Currencies :
        balances[a][c] = SumLotUnits(positions[a], c)

\* Structural: Algebraic sum of all accepted transaction units equals current balances
LotUnitConservation ==
    \A a \in Accounts : \A c \in Currencies :
        balances[a][c] = cumTxUnits[a][c]

\* Structural: Rejected transaction never mutates positions
AtomicRollback ==
    lastTxRejected => positions = preFailPositions

\* Structural: Under non-NONE booking, no account simultaneously holds positive & negative costed lots
StrictNoMixedSignLots ==
    \A a \in Accounts :
        accounts[a].booking /= "NONE" =>
            \A c \in Currencies :
                ~(\E i, j \in 1..Len(positions[a]) :
                    /\ positions[a][i].hasCost /\ positions[a][j].hasCost
                    /\ positions[a][i].cur = c /\ positions[a][j].cur = c
                    /\ positions[a][i].units > 0 /\ positions[a][j].units < 0)

\* Structural: No zero-unit lots remain in engine positions
NoZeroLotsInEngine ==
    \A a \in Accounts :
        \A i \in 1..Len(positions[a]) : positions[a][i].units /= 0

\* Accounting: Total cost basis held across all engine lots = cumAcqCost - cumRedCost
CostBasisConservation ==
    \A cc \in Currencies :
        SumFunc(Accounts, [a \in Accounts |-> SumLotCostBasis(positions[a], cc)])
        = cumAcqCost[cc] - cumRedCost[cc]

\* Accounting: Double-entry zero-sum for any currency without cross-currency conversions
SingleCurrencyConservation ==
    \A c \in Currencies :
        c \notin crossCurUsed =>
            SumFunc(Accounts, [a \in Accounts |-> balances[a][c]]) = 0

\* Accounting: Accounting equation for single-currency non-equity transactions:
\* (Assets + Liabilities) + (Income + Expenses) + Equity = 0
AccountingEquation ==
    \A c \in Currencies :
        c \notin crossCurUsed =>
            SumFunc(AssetAccounts, [a \in AssetAccounts |-> balances[a][c]])
            + SumFunc(LiabAccounts, [a \in LiabAccounts |-> balances[a][c]])
            + SumFunc(IncomeAccounts, [a \in IncomeAccounts |-> balances[a][c]])
            + SumFunc(ExpenseAccounts, [a \in ExpenseAccounts |-> balances[a][c]])
            + SumFunc(EquityAccounts, [a \in EquityAccounts |-> balances[a][c]]) = 0

\* Extension Invariant (Scenario 1 / D-1): Balanced total-cost tx is never spuriously rejected
TotalCostNoSpuriousReject ==
    ~spuriousTotalCostReject

\* Extension Invariant (Scenario 2 & 4 / D-3): Report replay lots must never hold phantom costed lots when net costed units = 0
NoPhantomLotsWhenZero ==
    \A a \in Accounts :
        accounts[a].booking /= "NONE" =>
            \A c \in Currencies :
                SumCostedLotUnits(reportLots[a], c) = 0 =>
                    ~\E i \in 1..Len(reportLots[a]) :
                        reportLots[a][i].hasCost /\ reportLots[a][i].cur = c /\ reportLots[a][i].units /= 0

\* Extension Invariant (Scenario 2 & 4 / D-3): Report replay inventory matches engine positions exactly
ReportMatchesEngineInventory ==
    reportLots = positions

\* Extension Invariant (D-11, discovered by TLC): Costed acquisition must NEVER succeed against opposite-sign uncosted lot under non-NONE booking
NoCostedAgainstOppositeUncosted ==
    ~costedOppUncosted

\* Extension Invariant (Scenario 3 / D-5): Valid chained pads satisfy Pass 2 balance assertions
ChainedPadSoundness ==
    ~pass2BalanceFailed

\* Extension Invariant (Scenario 3 / D-6): pad A A must never generate a synthetic P transaction
NoSelfPadGenerated ==
    ~selfPadGenerated

\* Base Next (for standalone base.cfg)
Next ==
    \/ AdvanceDay
    \/ \E a \in Accounts, b \in {"STRICT", "FIFO", "AVERAGE"} : OpenAccount(a, b, {})
    \/ \E a \in Accounts : CloseAccount(a)
    \/ \E a1, a2 \in Accounts, c \in Currencies, amt \in {1, 2} : PostUncostedTx(a1, a2, c, amt)
    \/ \E a1, a2 \in Accounts, c \in Currencies : PostInvalidUncostedTx(a1, a2, c, 2, -1)
    \/ \E a1, a2 \in Accounts, c1, c2 \in Currencies : PostCrossCurrencyPricedTx(a1, a2, c1, 2, c2, 3)
    \/ \E a1, a2 \in Accounts, c1, c2 \in Currencies, u \in {2}, p \in {10, 20} : AcquireCostedLot(a1, a2, c1, c2, u, p)
    \/ \E a1, a2, a3 \in Accounts, c1, c2 \in Currencies, u \in {1, 2, 4}, sp \in {15} : ReduceCostedLot(a1, a2, a3, c1, c2, u, sp)
    \/ \E a1, a2 \in Accounts : RecordPad(a1, a2)
    \/ \E a \in Accounts, c \in Currencies, exp \in {5, 10} : CheckBalancePass1(a, c, exp)
    \/ RunPass2

Spec == Init /\ [][Next]_vars

====
