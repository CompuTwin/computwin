--------------------------- MODULE Reconciliation ---------------------------
(*
 * TLA+ specification for the fabric-reconcile drift-detection algorithm.
 *
 * Models the core classification logic: given a set of desired links and a set
 * of observed links, each link is classified as "matched", "missing",
 * "unexpected", or "skipped" depending on set membership and the active lens.
 *
 * This deliberately abstracts away Conflict (attribute mismatch) and Stale
 * (evidence age) because those depend on per-link metadata rather than set
 * membership. The TLA+ model focuses on the partition/coverage properties
 * that are hardest to get right when the lens parameter is involved.
 *
 * Corresponds to: crates/fabric-reconcile/src/lib.rs  reconcile()
 *)

EXTENDS Naturals, FiniteSets

CONSTANTS
    Links   \* Bounded set of all possible link identifiers, e.g. {l1, l2, l3}

VARIABLES
    desired,        \* subset of Links present in the design
    observed,       \* subset of Links present in observed topology
    lens,           \* one of {"observed_only", "mixed", "desired_only"}
    classified,     \* function Links -> {"matched","missing","unexpected","skipped","unclassified"}
    done            \* whether classification is complete

vars == <<desired, observed, lens, classified, done>>

LensValues == {"observed_only", "mixed", "desired_only"}
Categories == {"matched", "missing", "unexpected", "skipped", "unclassified"}

-----------------------------------------------------------------------------
(* Type invariant *)

TypeOK ==
    /\ desired    \subseteq Links
    /\ observed   \subseteq Links
    /\ lens       \in LensValues
    /\ classified \in [Links -> Categories]
    /\ done       \in BOOLEAN

-----------------------------------------------------------------------------
(* Initial state: pick any desired/observed subsets and any lens;
   all links start unclassified. *)

Init ==
    /\ desired    \in SUBSET Links
    /\ observed   \in SUBSET Links
    /\ lens       \in LensValues
    /\ classified = [l \in Links |-> "unclassified"]
    /\ done       = FALSE

-----------------------------------------------------------------------------
(* Classification action for a single link.
 *
 * Mirrors the Rust reconcile() match arms:
 *   - (Some(des), Some(obs))  -> matched  (ignoring attribute conflicts)
 *   - (Some(des), None)       -> missing  IF lens /= observed_only ELSE skipped
 *   - (None, Some(obs))       -> unexpected
 *   - (None, None)            -> skipped  (link not in universe of interest)
 *)

Classify(l) ==
    /\ classified[l] = "unclassified"
    /\ done = FALSE
    /\ LET inDesired  == l \in desired
           inObserved == l \in observed
       IN classified' = [classified EXCEPT ![l] =
            CASE inDesired /\ inObserved ->
                    "matched"
              [] inDesired /\ ~inObserved ->
                    IF lens = "observed_only"
                    THEN "skipped"
                    ELSE "missing"
              [] ~inDesired /\ inObserved ->
                    "unexpected"
              [] ~inDesired /\ ~inObserved ->
                    "skipped"
          ]
    /\ UNCHANGED <<desired, observed, lens, done>>

(* Mark classification as complete once every link is classified. *)

Finish ==
    /\ done = FALSE
    /\ \A l \in Links : classified[l] /= "unclassified"
    /\ done' = TRUE
    /\ UNCHANGED <<desired, observed, lens, classified>>

Next == \/ \E l \in Links : Classify(l)
        \/ Finish

Spec == Init /\ [][Next]_vars /\ WF_vars(Next)

-----------------------------------------------------------------------------
(* Safety invariants *)

(* A link classified as "matched" must be in both desired and observed. *)
MatchedCorrect ==
    \A l \in Links :
        classified[l] = "matched" => (l \in desired /\ l \in observed)

(* A link classified as "missing" must be in desired but not observed. *)
MissingCorrect ==
    \A l \in Links :
        classified[l] = "missing" => (l \in desired /\ l \notin observed)

(* A link classified as "unexpected" must be in observed but not desired. *)
UnexpectedCorrect ==
    \A l \in Links :
        classified[l] = "unexpected" => (l \notin desired /\ l \in observed)

(* Each link is in at most one real category (matched/missing/unexpected).
   "skipped" and "unclassified" are meta-categories, not diff outputs. *)
DiffPartition ==
    \A l \in Links :
        Cardinality({c \in {"matched", "missing", "unexpected"} :
                     classified[l] = c}) <= 1

(* Lens consistency: observed_only lens never produces "missing" diffs. *)
LensConsistency ==
    lens = "observed_only" =>
        \A l \in Links : classified[l] /= "missing"

-----------------------------------------------------------------------------
(* Liveness: every link in desired \cup observed is eventually classified
   (not left "unclassified"). Links outside both sets are "skipped". *)

NoDiffLost ==
    <>(\A l \in (desired \cup observed) : classified[l] /= "unclassified")

(* Completed classifications must equal the expected sets, not merely be
 * individually plausible when present. This rejects an all-skipped result. *)
ExactClassification ==
    done =>
        /\ {l \in Links : classified[l] = "matched"} = desired \cap observed
        /\ {l \in Links : classified[l] = "missing"} =
            IF lens = "observed_only" THEN {} ELSE desired \ observed
        /\ {l \in Links : classified[l] = "unexpected"} = observed \ desired
        /\ {l \in Links : classified[l] = "skipped"} =
            (Links \ (desired \cup observed)) \cup
            (IF lens = "observed_only" THEN desired \ observed ELSE {})

(* Termination: classification eventually completes. *)
Termination == <>done

=============================================================================
