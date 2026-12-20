---- MODULE LoaderWatcher ----
EXTENDS Integers, Sequences, FiniteSets, TLC

\* ============================================================================
\* Pinto Loader Cache, Speculative Document Discovery, Live Watcher, SSE
\* Publication, and Date-Checkpointed Incremental Evaluation TLA+ Specification
\* Faithfully models src/loader.rs and src/web.rs (CC0-1.0).
\* ============================================================================

CONSTANTS
    Files,        \* Set of ledger files (e.g. {"main", "a", "b"})
    Days,         \* Logical entry days (e.g. {1, 2, 3})
    MaxEdits      \* Bound on filesystem mutations for exhaustive BFS

VARIABLES
    \* Filesystem state:
    fsContent,        \* [File -> [ver: Nat, day: Days, delta: Int, isGlobal: BOOLEAN, hasDocDecl: BOOLEAN]]
    fsIncluded,       \* SUBSET Files — currently matched by include/glob graph
    fsDocExists,      \* BOOLEAN — whether a discoverable dated document exists on disk
    editCount,        \* Number of edits performed so far

    \* Loader Cache (src/loader.rs:232-235):
    parseCache,       \* [File -> [ver: Nat, day: Days, delta: Int, isGlobal: BOOLEAN, hasDocDecl: BOOLEAN]] (0 = absent)
    lastDeclared,     \* BOOLEAN — cached declared-account state for speculative doc discovery
    cachedCheckpoints,\* [Days -> Int] — chronological balance checkpoints (day -> cumulative balance <= day)
    checkpointsValid, \* BOOLEAN — whether cachedCheckpoints are valid for reuse

    \* Live Refresh Worker & Publication (src/web.rs:470-501):
    refreshLock,      \* BOOLEAN — AppState.cache mutex held during scan + evaluate + publish
    scanState,        \* "idle" | "scanned"
    scanRev,          \* Revision token of in-progress scan (tuple of fs state)
    scanBalance,      \* Evaluated balance of in-progress scan (incremental or full)
    scanFullBalance,  \* Ground-truth full from-scratch evaluation of scanned graph (ghost oracle!)
    scanHasDoc,       \* Whether scanned graph discovered the document
    scanOrderSeq,     \* Canonical deterministic file ordering

    \* Published Snapshot & SSE Client (src/web.rs:30, 470-480):
    pubRev,           \* Currently published Snapshot revision
    pubBalance,       \* Currently published Snapshot balance
    pubSeq,           \* Monotonic publication sequence number
    sseClientRev,     \* Last revision delivered to SSE subscriber
    sseClientSeq      \* Monotonic sequence observed by SSE subscriber

vars == <<
    fsContent, fsIncluded, fsDocExists, editCount,
    parseCache, lastDeclared, cachedCheckpoints, checkpointsValid,
    refreshLock, scanState, scanRev, scanBalance, scanFullBalance,
    scanHasDoc, scanOrderSeq, pubRev, pubBalance, pubSeq,
    sseClientRev, sseClientSeq
>>

\* ----------------------------------------------------------------------------
\* Pure Reference Semantics (Ground-Truth From-Scratch Load)
\* ----------------------------------------------------------------------------

RECURSIVE SumBalanceSet(_, _, _)
SumBalanceSet(S, content, maxDay) ==
    IF S = {} THEN 0
    ELSE LET f == CHOOSE x \in S : TRUE
             c == content[f]
         IN (IF c.day <= maxDay THEN c.delta ELSE 0)
            + SumBalanceSet(S \ {f}, content, maxDay)

AnyDeclared(S, content) ==
    \E f \in S : content[f].hasDocDecl

\* Exact revision digest of current filesystem graph (content + includes + discovered docs)
GraphRev(S, content, docExists) ==
    [inc |-> S,
     vers |-> [f \in Files |-> IF f \in S THEN content[f].ver ELSE 0],
     doc |-> (docExists /\ AnyDeclared(S, content))]

\* Ground-truth balance of the entire included graph
FullBalance(S, content) ==
    SumBalanceSet(S, content, 3)

\* Compute fresh chronological checkpoints for each day d in Days
BuildCheckpoints(S, content) ==
    [d \in Days |-> SumBalanceSet(S, content, d)]

\* Earliest dirty day across changed/added/removed files relative to parseCache
FileChanged(f, inc, content, cache) ==
    \/ (f \in inc /\ cache[f].ver /= content[f].ver)
    \/ (f \notin inc /\ cache[f].ver /= 0)

AnyGlobalInvalidator(inc, content, cache) ==
    \E f \in Files :
        FileChanged(f, inc, content, cache)
        /\ (content[f].isGlobal \/ cache[f].isGlobal)

DirtyDays(inc, content, cache) ==
    {content[f].day : f \in {x \in inc : FileChanged(x, inc, content, cache)}}
    \cup
    {cache[f].day : f \in {x \in Files : cache[x].ver /= 0 /\ FileChanged(x, inc, content, cache)}}

MinDaySet(D) == CHOOSE d \in D : \A x \in D : d <= x

\* Date-checkpointed incremental evaluation (OPT-4):
\* If checkpoints are valid and no global invalidator (option/pad/open/close) changed,
\* resume from checkpoint strictly before minDirtyDay and add entries on days >= minDirtyDay!
IncrementalEval(inc, content, cache, ckpts, valid) ==
    LET dirty == DirtyDays(inc, content, cache)
    IN IF ~valid \/ AnyGlobalInvalidator(inc, content, cache) \/ dirty = {} THEN
           FullBalance(inc, content)
       ELSE LET minD == MinDaySet(dirty)
                prefixBal == IF minD > 1 THEN ckpts[minD - 1] ELSE 0
                suffixBal == SumBalanceSet({f \in inc : content[f].day >= minD}, content, 3)
            IN prefixBal + suffixBal

\* ----------------------------------------------------------------------------
\* Initial State
\* ----------------------------------------------------------------------------

InitRec == [ver |-> 1, day |-> 1, delta |-> 10, isGlobal |-> FALSE, hasDocDecl |-> TRUE]
EmptyCacheRec == [ver |-> 0, day |-> 1, delta |-> 0, isGlobal |-> FALSE, hasDocDecl |-> FALSE]

Init ==
    /\ fsContent = [f \in Files |-> InitRec]
    /\ fsIncluded = Files
    /\ fsDocExists = TRUE
    /\ editCount = 0
    /\ parseCache = [f \in Files |-> InitRec]
    /\ lastDeclared = TRUE
    /\ cachedCheckpoints = BuildCheckpoints(Files, [f \in Files |-> InitRec])
    /\ checkpointsValid = TRUE
    /\ refreshLock = FALSE
    /\ scanState = "idle"
    /\ scanRev = GraphRev(Files, [f \in Files |-> InitRec], TRUE)
    /\ scanBalance = FullBalance(Files, [f \in Files |-> InitRec])
    /\ scanFullBalance = FullBalance(Files, [f \in Files |-> InitRec])
    /\ scanHasDoc = TRUE
    /\ scanOrderSeq = Files
    /\ pubRev = GraphRev(Files, [f \in Files |-> InitRec], TRUE)
    /\ pubBalance = FullBalance(Files, [f \in Files |-> InitRec])
    /\ pubSeq = 1
    /\ sseClientRev = GraphRev(Files, [f \in Files |-> InitRec], TRUE)
    /\ sseClientSeq = 1

\* ----------------------------------------------------------------------------
\* Filesystem Mutation Actions (Concurrent with Reload Worker)
\* ----------------------------------------------------------------------------

\* Edit a file's transaction delta, day, global-invalidator flag, or account declaration
EditFile(f, newDay, newDelta, newGlobal, newDecl) ==
    /\ editCount < MaxEdits
    /\ f \in Files
    /\ fsContent' = [fsContent EXCEPT ![f] =
           [ver |-> @.ver + 1, day |-> newDay, delta |-> newDelta,
            isGlobal |-> newGlobal, hasDocDecl |-> newDecl]]
    /\ editCount' = editCount + 1
    /\ UNCHANGED <<fsIncluded, fsDocExists, parseCache, lastDeclared,
                   cachedCheckpoints, checkpointsValid, refreshLock, scanState,
                   scanRev, scanBalance, scanFullBalance, scanHasDoc, scanOrderSeq,
                   pubRev, pubBalance, pubSeq, sseClientRev, sseClientSeq>>

\* Add or remove a file from the include/glob graph (create / delete / rename)
ToggleIncludeFile(f) ==
    /\ editCount < MaxEdits
    /\ f \in Files
    /\ fsIncluded' = IF f \in fsIncluded THEN fsIncluded \ {f} ELSE fsIncluded \cup {f}
    /\ editCount' = editCount + 1
    /\ UNCHANGED <<fsContent, fsDocExists, parseCache, lastDeclared,
                   cachedCheckpoints, checkpointsValid, refreshLock, scanState,
                   scanRev, scanBalance, scanFullBalance, scanHasDoc, scanOrderSeq,
                   pubRev, pubBalance, pubSeq, sseClientRev, sseClientSeq>>

\* Create or delete a dated document in the document directory
ToggleDocument ==
    /\ editCount < MaxEdits
    /\ fsDocExists' = ~fsDocExists
    /\ editCount' = editCount + 1
    /\ UNCHANGED <<fsContent, fsIncluded, parseCache, lastDeclared,
                   cachedCheckpoints, checkpointsValid, refreshLock, scanState,
                   scanRev, scanBalance, scanFullBalance, scanHasDoc, scanOrderSeq,
                   pubRev, pubBalance, pubSeq, sseClientRev, sseClientSeq>>

\* ----------------------------------------------------------------------------
\* Reload Worker Actions (src/loader.rs + src/web.rs:482-501)
\* ----------------------------------------------------------------------------

\* Acquire AppState.cache mutex, scan graph + speculative doc discovery,
\* update parse cache & prune removed files, and evaluate (incrementally if valid).
BeginRefreshScan ==
    /\ ~refreshLock
    /\ scanState = "idle"
    /\ LET inc == fsIncluded
           content == fsContent
           docExists == fsDocExists
           curDeclared == AnyDeclared(inc, content)
           \* Speculative doc discovery (src/loader.rs:702-720):
           \* If declared changed since lastDeclared, rescan with new declared set!
           discoveredDoc == IF lastDeclared = curDeclared
                            THEN (docExists /\ lastDeclared)
                            ELSE (docExists /\ curDeclared)
           rev == GraphRev(inc, content, docExists)
           incBal == IncrementalEval(inc, content, parseCache, cachedCheckpoints, checkpointsValid)
           fullBal == FullBalance(inc, content)
           \* Prune removed files from parseCache & update active files (src/loader.rs:744)
           newCache == [f \in Files |-> IF f \in inc THEN content[f] ELSE EmptyCacheRec]
       IN /\ refreshLock' = TRUE
          /\ scanState' = "scanned"
          /\ scanRev' = rev
          /\ scanBalance' = incBal
          /\ scanFullBalance' = fullBal
          /\ scanHasDoc' = discoveredDoc
          /\ scanOrderSeq' = inc
          /\ parseCache' = newCache
          /\ lastDeclared' = curDeclared
          /\ cachedCheckpoints' = BuildCheckpoints(inc, content)
          /\ checkpointsValid' = TRUE
          /\ UNCHANGED <<fsContent, fsIncluded, fsDocExists, editCount,
                         pubRev, pubBalance, pubSeq, sseClientRev, sseClientSeq>>

\* Publish snapshot atomically via watch::Sender::send_replace and release mutex
PublishRefresh ==
    /\ refreshLock
    /\ scanState = "scanned"
    /\ IF scanRev /= pubRev THEN
           /\ pubRev' = scanRev
           /\ pubBalance' = scanBalance
           /\ pubSeq' = pubSeq + 1
       ELSE
           /\ UNCHANGED <<pubRev, pubBalance, pubSeq>>
    /\ refreshLock' = FALSE
    /\ scanState' = "idle"
    /\ UNCHANGED <<fsContent, fsIncluded, fsDocExists, editCount,
                   parseCache, lastDeclared, cachedCheckpoints, checkpointsValid,
                   scanRev, scanBalance, scanFullBalance, scanHasDoc, scanOrderSeq,
                   sseClientRev, sseClientSeq>>

\* SSE subscriber receives latest watch::Receiver update (src/web.rs:471-479)
SseDeliver ==
    /\ sseClientSeq < pubSeq
    /\ sseClientRev' = pubRev
    /\ sseClientSeq' = pubSeq
    /\ UNCHANGED <<fsContent, fsIncluded, fsDocExists, editCount,
                   parseCache, lastDeclared, cachedCheckpoints, checkpointsValid,
                   refreshLock, scanState, scanRev, scanBalance, scanFullBalance,
                   scanHasDoc, scanOrderSeq, pubRev, pubBalance, pubSeq>>

Next ==
    \/ \E f \in Files, d \in Days, delta \in {5, 20}, g \in {FALSE, TRUE}, decl \in {FALSE, TRUE} :
           EditFile(f, d, delta, g, decl)
    \/ \E f \in Files : ToggleIncludeFile(f)
    \/ ToggleDocument
    \/ BeginRefreshScan
    \/ PublishRefresh
    \/ SseDeliver

\* ----------------------------------------------------------------------------
\* Safety Invariants
\* ----------------------------------------------------------------------------

\* OPT-4 Core Soundness: Date-checkpointed incremental evaluation ALWAYS matches
\* full from-scratch evaluation across every possible file edit, deletion, and invalidator!
CheckpointMatchesFullEval ==
    scanState = "scanned" => scanBalance = scanFullBalance

\* Speculative Document Discovery Soundness (src/loader.rs:702-720):
\* Discovered document state ALWAYS matches exact ground-truth graph revision!
SpeculativeDocSoundness ==
    scanState = "scanned" => scanHasDoc = scanRev.doc

\* Parse Cache Pruning: No removed file lingers in parseCache after a scan
CachePrunesRemovedFiles ==
    scanState = "scanned" =>
        \A f \in Files : (f \notin scanOrderSeq => parseCache[f].ver = 0)

\* Monotonic SSE Publication: SSE client never observes an older publication sequence
MonotonicSsePublication ==
    sseClientSeq <= pubSeq

\* Consistency of published snapshot: whenever pubRev equals current disk graph,
\* pubBalance equals exact ground-truth FullBalance!
PublishedSnapshotConsistent ==
    pubRev = GraphRev(fsIncluded, fsContent, fsDocExists) =>
        pubBalance = FullBalance(fsIncluded, fsContent)

Spec == Init /\ [][Next]_vars

====
