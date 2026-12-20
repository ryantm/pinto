---- MODULE Trace_Accounting ----
EXTENDS Accounting, Json, IOUtils, SequencesExt, TLC

\* ============================================================================
\* Trace Validation Specification for Pinto
\* Replays real NDJSON execution traces collected from Pinto against base.tla
\* and checks strong post-state equivalence on balances, lots, and errors.
\* ============================================================================

JsonFile ==
    IF "JSON" \in DOMAIN IOEnv THEN IOEnv.JSON
    ELSE "../traces/basic.ndjson"

TraceLog == ndJsonDeserialize(JsonFile)

VARIABLE l

traceVars == <<vars, l>>

TraceInit ==
    /\ Init
    /\ l = 1

logline == TraceLog[l]

\* Strong post-state validation: checks balances & engine lot counts for affected accounts!
ValidateBalances(ev) ==
    \A a \in DOMAIN ev.post_balances :
        \A c \in DOMAIN ev.post_balances[a] :
            balances'[a][c] = ev.post_balances[a][c]

ValidateLotCounts(ev) ==
    \A a \in DOMAIN ev.post_lot_counts :
        Len(positions'[a]) = ev.post_lot_counts[a]

ValidateReportLotCounts(ev) ==
    IF "post_report_lot_counts" \in DOMAIN ev THEN
        \A a \in DOMAIN ev.post_report_lot_counts :
            Len(reportLots'[a]) = ev.post_report_lot_counts[a]
    ELSE TRUE

ValidatePostState(ev) ==
    /\ ValidateBalances(ev)
    /\ ValidateLotCounts(ev)
    /\ ValidateReportLotCounts(ev)
    /\ ("rejected" \in DOMAIN ev => lastTxRejected' = ev.rejected)

\* Silent day advance when next trace event has a later logical day
SilentAdvanceDay ==
    /\ l <= Len(TraceLog)
    /\ "day" \in DOMAIN logline
    /\ logline.day > day
    /\ AdvanceDay
    /\ UNCHANGED l

TraceOpenAccount ==
    /\ l <= Len(TraceLog)
    /\ logline.event = "OpenAccount"
    /\ logline.day = day
    /\ OpenAccount(logline.account, logline.booking, {})
    /\ ValidatePostState(logline)
    /\ l' = l + 1

TraceCloseAccount ==
    /\ l <= Len(TraceLog)
    /\ logline.event = "CloseAccount"
    /\ logline.day = day
    /\ CloseAccount(logline.account)
    /\ ValidatePostState(logline)
    /\ l' = l + 1

TracePostUncostedTx ==
    /\ l <= Len(TraceLog)
    /\ logline.event = "PostUncostedTx"
    /\ logline.day = day
    /\ PostUncostedTx(logline.a1, logline.a2, logline.cur, logline.amt)
    /\ ValidatePostState(logline)
    /\ l' = l + 1

TracePostInvalidUncostedTx ==
    /\ l <= Len(TraceLog)
    /\ logline.event = "PostInvalidUncostedTx"
    /\ logline.day = day
    /\ PostInvalidUncostedTx(logline.a1, logline.a2, logline.cur, logline.amt1, logline.amt2)
    /\ ValidatePostState(logline)
    /\ l' = l + 1

TracePostCrossCurrencyPricedTx ==
    /\ l <= Len(TraceLog)
    /\ logline.event = "PostCrossCurrencyPricedTx"
    /\ logline.day = day
    /\ PostCrossCurrencyPricedTx(logline.a1, logline.a2, logline.cur1, logline.units1, logline.cur2, logline.rate)
    /\ ValidatePostState(logline)
    /\ l' = l + 1

TracePostSameCurrencyPriceTx ==
    /\ l <= Len(TraceLog)
    /\ logline.event = "PostSameCurrencyPriceTx"
    /\ logline.day = day
    /\ PostSameCurrencyPriceTx(logline.a1, logline.a2, logline.cur, logline.units1, logline.rate)
    /\ ValidatePostState(logline)
    /\ l' = l + 1

TracePostTotalCostDivTx ==
    /\ l <= Len(TraceLog)
    /\ logline.event = "PostTotalCostDivTx"
    /\ logline.day = day
    /\ PostTotalCostDivTx(logline.aStock, logline.aCash, logline.stockCur, logline.cashCur, logline.units, logline.total)
    /\ ValidatePostState(logline)
    /\ l' = l + 1

TraceAcquireCostedLot ==
    /\ l <= Len(TraceLog)
    /\ logline.event = "AcquireCostedLot"
    /\ logline.day = day
    /\ AcquireCostedLot(logline.aStock, logline.aCash, logline.stockCur, logline.cashCur, logline.units, logline.per)
    /\ ValidatePostState(logline)
    /\ l' = l + 1

TraceReduceCostedLot ==
    /\ l <= Len(TraceLog)
    /\ logline.event = "ReduceCostedLot"
    /\ logline.day = day
    /\ ReduceCostedLot(logline.aStock, logline.aCash, logline.aGain, logline.stockCur, logline.cashCur, logline.reduceUnits, logline.salePrice)
    /\ ValidatePostState(logline)
    /\ l' = l + 1

TraceRecordPad ==
    /\ l <= Len(TraceLog)
    /\ logline.event = "RecordPad"
    /\ logline.day = day
    /\ RecordPad(logline.target, logline.src)
    /\ ValidatePostState(logline)
    /\ l' = l + 1

TraceCheckBalancePass1 ==
    /\ l <= Len(TraceLog)
    /\ logline.event = "CheckBalancePass1"
    /\ logline.day = day
    /\ CheckBalancePass1(logline.acct, logline.cur, logline.expected)
    /\ ValidatePostState(logline)
    /\ l' = l + 1

TraceRunPass2 ==
    /\ l <= Len(TraceLog)
    /\ logline.event = "RunPass2"
    /\ RunPass2
    /\ ValidatePostState(logline)
    /\ ("pass2_failed" \in DOMAIN logline => pass2BalanceFailed' = logline.pass2_failed)
    /\ l' = l + 1

TraceDone ==
    /\ l > Len(TraceLog)
    /\ UNCHANGED traceVars

TraceNext ==
    \/ SilentAdvanceDay
    \/ TraceOpenAccount
    \/ TraceCloseAccount
    \/ TracePostUncostedTx
    \/ TracePostInvalidUncostedTx
    \/ TracePostCrossCurrencyPricedTx
    \/ TracePostSameCurrencyPriceTx
    \/ TracePostTotalCostDivTx
    \/ TraceAcquireCostedLot
    \/ TraceReduceCostedLot
    \/ TraceRecordPad
    \/ TraceCheckBalancePass1
    \/ TraceRunPass2
    \/ TraceDone

TraceSpec == TraceInit /\ [][TraceNext]_traceVars /\ WF_traceVars(TraceNext)

TraceMatched == <>(l > Len(TraceLog))

====
