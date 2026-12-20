---- MODULE MC_Accounting ----
EXTENDS Accounting

CONSTANTS
    TxLimit,
    InvalidTxLimit,
    LotAcqLimit,
    LotRedLimit,
    PadLimit,
    BalCheckLimit,
    SameCurFaultLimit,
    TotalCostDivFaultLimit,
    AllowAverageBooking,
    AllowSelfPad

VARIABLE counts

mcVars == <<vars, counts>>

InitCounts ==
    [tx |-> 0, invTx |-> 0, acq |-> 0, red |-> 0,
     pad |-> 0, bal |-> 0, sameCur |-> 0, totalDiv |-> 0]

MCInit ==
    /\ Init
    /\ counts = InitCounts

MCAdvanceDay ==
    /\ AdvanceDay
    /\ UNCHANGED counts

MCOpenAccount ==
    \E a \in Accounts :
        LET bookings == IF AllowAverageBooking THEN {"STRICT", "FIFO", "AVERAGE"} ELSE {"STRICT", "FIFO"}
        IN \E b \in bookings :
            /\ OpenAccount(a, b, {})
            /\ UNCHANGED counts

MCCloseAccount ==
    \E a \in Accounts :
        /\ CloseAccount(a)
        /\ UNCHANGED counts

MCPostUncostedTx ==
    /\ counts.tx < TxLimit
    /\ \E a1, a2 \in Accounts, c \in Currencies, amt \in {2, 5} :
           PostUncostedTx(a1, a2, c, amt)
    /\ counts' = [counts EXCEPT !.tx = @ + 1]

MCPostInvalidUncostedTx ==
    /\ counts.invTx < InvalidTxLimit
    /\ \E a1, a2 \in Accounts, c \in Currencies :
           PostInvalidUncostedTx(a1, a2, c, 5, -3)
    /\ counts' = [counts EXCEPT !.invTx = @ + 1]

MCPostCrossCurrencyPricedTx ==
    /\ counts.tx < TxLimit
    /\ \E a1, a2 \in Accounts, c1, c2 \in Currencies :
           PostCrossCurrencyPricedTx(a1, a2, c1, 2, c2, 3)
    /\ counts' = [counts EXCEPT !.tx = @ + 1]

MCPostSameCurrencyPriceTx ==
    /\ counts.sameCur < SameCurFaultLimit
    /\ \E a1, a2 \in Accounts, c \in Currencies :
           PostSameCurrencyPriceTx(a1, a2, c, 5, 2)
    /\ counts' = [counts EXCEPT !.sameCur = @ + 1]

MCPostTotalCostDivTx ==
    /\ counts.totalDiv < TotalCostDivFaultLimit
    /\ \E a1, a2 \in Accounts, c1, c2 \in Currencies :
           PostTotalCostDivTx(a1, a2, c1, c2, 3, 10)
    /\ counts' = [counts EXCEPT !.totalDiv = @ + 1]

MCAcquireCostedLot ==
    /\ counts.acq < LotAcqLimit
    /\ \E a1, a2 \in Accounts, c1, c2 \in Currencies, p \in {10, 20} :
           AcquireCostedLot(a1, a2, c1, c2, 2, p)
    /\ counts' = [counts EXCEPT !.acq = @ + 1]

MCReduceCostedLot ==
    /\ counts.red < LotRedLimit
    /\ \E a1, a2, a3 \in Accounts, c1, c2 \in Currencies, u \in {1, 2, 4} :
           ReduceCostedLot(a1, a2, a3, c1, c2, u, 15)
    /\ counts' = [counts EXCEPT !.red = @ + 1]

MCRecordPad ==
    /\ counts.pad < PadLimit
    /\ \E a1, a2 \in Accounts :
           /\ (AllowSelfPad \/ a1 /= a2)
           /\ RecordPad(a1, a2)
    /\ counts' = [counts EXCEPT !.pad = @ + 1]

MCCheckBalancePass1 ==
    /\ counts.bal < BalCheckLimit
    /\ \E a \in Accounts, c \in Currencies, exp \in {5, 10} :
           CheckBalancePass1(a, c, exp)
    /\ counts' = [counts EXCEPT !.bal = @ + 1]

MCRunPass2 ==
    /\ RunPass2
    /\ UNCHANGED counts

MCNext ==
    \/ MCAdvanceDay
    \/ MCOpenAccount
    \/ MCCloseAccount
    \/ MCPostUncostedTx
    \/ MCPostInvalidUncostedTx
    \/ MCPostCrossCurrencyPricedTx
    \/ MCPostSameCurrencyPriceTx
    \/ MCPostTotalCostDivTx
    \/ MCAcquireCostedLot
    \/ MCReduceCostedLot
    \/ MCRecordPad
    \/ MCCheckBalancePass1
    \/ MCRunPass2

MCSpec == MCInit /\ [][MCNext]_mcVars

MCInitOpen ==
    /\ day = 1
    /\ \E stockBooking \in (IF AllowAverageBooking THEN {"STRICT", "FIFO", "AVERAGE"} ELSE {"STRICT"}) :
        accounts = [a \in Accounts |-> [
           open |-> TRUE, closed |-> FALSE, closeDay |-> 0,
           booking |-> IF a = "Assets:Stock" THEN stockBooking ELSE "STRICT",
           allowed |-> {}]]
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
    /\ counts = InitCounts

MCNextOpen ==
    \/ MCAdvanceDay
    \/ MCPostUncostedTx
    \/ MCPostInvalidUncostedTx
    \/ MCPostCrossCurrencyPricedTx
    \/ MCPostSameCurrencyPriceTx
    \/ MCPostTotalCostDivTx
    \/ MCAcquireCostedLot
    \/ MCReduceCostedLot
    \/ MCRecordPad
    \/ MCCheckBalancePass1
    \/ MCRunPass2

MCSpecOpen == MCInitOpen /\ [][MCNextOpen]_mcVars

====
