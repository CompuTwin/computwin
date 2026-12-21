----------------------------- MODULE StructuralHDL -----------------------------
\* Supplementary bounded HDL boundary contract. Acceptance here is an abstract
\* decision, NOT a checked Rust refinement receipt. Source digests are opaque
\* tokens; hash correctness and HDL/Tcl parser correctness are outside this model.
EXTENDS Naturals, FiniteSets

InputKinds == {"hdl", "spec", "constraints"}
Revisions == {"A", "B"}
OtherRevision(revision) == IF revision = "A" THEN "B" ELSE "A"
SourceVariants(inputs) == {inputs} \cup
    {[inputs EXCEPT ![kind] = OtherRevision(@)] : kind \in InputKinds}
ExpectedFacts(spec) == [capacity |-> IF spec = "A" THEN 64 ELSE 128,
                        length |-> IF spec = "A" THEN 1000 ELSE 2000]
WrongFacts(spec) == [ExpectedFacts(spec) EXCEPT !.capacity = @ + 1]
ExpectedConnections(hdl) == IF hdl = "A" THEN
    {[cable |-> "c0", a |-> "left0", b |-> "right0"],
     [cable |-> "c1", a |-> "left1", b |-> "right1"]}
    ELSE
    {[cable |-> "c0", a |-> "left0", b |-> "right1"],
     [cable |-> "c1", a |-> "left1", b |-> "right0"]}
ConstraintMaximum(tcl) == IF tcl = "A" THEN 1500 ELSE 2500
\* One resolver decision (RT-ARCH-124): the captured constraints permit a finite
\* set of choices; a producer may select any of the three opaque choices.
Choices == {"p0", "p1", "p2"}
Permitted(tcl) == IF tcl = "A" THEN {"p0", "p1"} ELSE {"p1", "p2"}

VARIABLES stage, capturedInputs, currentInputs, parsedSpec, parsedTcl,
          candidateFacts, candidateConnections, candidateChoice, outcome
vars == <<stage, capturedInputs, currentInputs, parsedSpec, parsedTcl,
          candidateFacts, candidateConnections, candidateChoice, outcome>>

Init == /\ stage = "inputs"
        /\ capturedInputs \in [InputKinds -> Revisions]
        /\ currentInputs = capturedInputs
        /\ parsedSpec = "None" /\ parsedTcl = "None"
        /\ candidateFacts = [capacity |-> 0, length |-> 0]
        /\ candidateConnections = {}
        /\ candidateChoice = "None"
        /\ outcome = "pending"

BuildCandidate ==
    /\ stage = "inputs"
    /\ stage' = "candidate"
    /\ currentInputs' \in SourceVariants(capturedInputs)
    /\ parsedSpec' \in Revisions /\ parsedTcl' \in Revisions
    /\ candidateFacts' \in {ExpectedFacts(capturedInputs["spec"]),
                             WrongFacts(capturedInputs["spec"])}
    /\ candidateConnections' \in {ExpectedConnections(capturedInputs["hdl"]),
          ExpectedConnections(OtherRevision(capturedInputs["hdl"]))}
    /\ candidateChoice' \in Choices
    /\ UNCHANGED <<capturedInputs, outcome>>

SourceBound == /\ currentInputs = capturedInputs
               /\ parsedSpec = capturedInputs["spec"]
               /\ parsedTcl = capturedInputs["constraints"]
SemanticallyFaithful ==
    /\ candidateFacts = ExpectedFacts(capturedInputs["spec"])
    /\ candidateConnections = ExpectedConnections(capturedInputs["hdl"])
    /\ candidateChoice \in Permitted(parsedTcl)
ConstraintsHold == candidateFacts.length <= ConstraintMaximum(capturedInputs["constraints"])
Decision == IF ~SourceBound THEN "input_error"
            ELSE IF ~SemanticallyFaithful THEN "rejected"
            ELSE IF ~ConstraintsHold THEN "infeasible"
            ELSE "accepted"
Decide == /\ stage = "candidate"
          /\ stage' = "done"
          /\ outcome' = Decision
          /\ UNCHANGED <<capturedInputs, currentInputs, parsedSpec, parsedTcl,
                          candidateFacts, candidateConnections, candidateChoice>>
Next == BuildCandidate \/ Decide \/ (/\ stage = "done" /\ UNCHANGED vars)
Spec == Init /\ [][Next]_vars /\ WF_vars(BuildCandidate) /\ WF_vars(Decide)

TypeOK ==
    /\ stage \in {"inputs", "candidate", "done"}
    /\ capturedInputs \in [InputKinds -> Revisions]
    /\ currentInputs \in [InputKinds -> Revisions]
    /\ parsedSpec \in Revisions \cup {"None"}
    /\ parsedTcl \in Revisions \cup {"None"}
    /\ candidateFacts \in [capacity : {0,64,65,128,129}, length : {0,1000,2000}]
    /\ candidateConnections \subseteq [cable : {"c0", "c1"},
                                         a : {"left0", "left1"}, b : {"right0", "right1"}]
    /\ candidateChoice \in Choices \cup {"None"}
    /\ outcome \in {"pending", "accepted", "rejected", "input_error", "infeasible"}

\* Independent decision oracle: do not reuse Decision, SourceBound, or
\* SemanticallyFaithful, so bypassing a production predicate is observable.
DecisionCorrect == stage = "done" =>
    CASE currentInputs # capturedInputs \/ capturedInputs["spec"] # parsedSpec
         \/ capturedInputs["constraints"] # parsedTcl -> outcome = "input_error"
      [] ExpectedFacts(capturedInputs["spec"]) # candidateFacts
         \/ ExpectedConnections(capturedInputs["hdl"]) # candidateConnections
         \/ candidateChoice \notin Permitted(capturedInputs["constraints"]) -> outcome = "rejected"
      [] candidateFacts.length > ConstraintMaximum(capturedInputs["constraints"]) -> outcome = "infeasible"
      [] OTHER -> outcome = "accepted"
AcceptedSourcesExact == outcome = "accepted" =>
    /\ capturedInputs = currentInputs
    /\ capturedInputs["spec"] = parsedSpec
    /\ capturedInputs["constraints"] = parsedTcl
AcceptedRelationsExact == outcome = "accepted" =>
    /\ ExpectedFacts(capturedInputs["spec"]) = candidateFacts
    /\ ExpectedConnections(capturedInputs["hdl"]) = candidateConnections
AcceptedChoicePermitted == outcome = "accepted" =>
    candidateChoice \in Permitted(capturedInputs["constraints"])
AcceptedConstraintsHold == outcome = "accepted" =>
    ConstraintMaximum(capturedInputs["constraints"]) >= candidateFacts.length
ValidCandidateAccepted ==
    (/\ stage = "done" /\ capturedInputs = currentInputs
     /\ capturedInputs["spec"] = parsedSpec
     /\ capturedInputs["constraints"] = parsedTcl
     /\ ExpectedFacts(capturedInputs["spec"]) = candidateFacts
     /\ ExpectedConnections(capturedInputs["hdl"]) = candidateConnections
     /\ candidateChoice \in Permitted(capturedInputs["constraints"])
     /\ ConstraintMaximum(capturedInputs["constraints"]) >= candidateFacts.length)
    => outcome = "accepted"
EventuallyDecided == <>(stage = "done")

\* These intentionally false safety properties are used only by the witness
\* runner. Concrete named counterexamples prove coverage; generic failures do not.
NoFeasibleAcceptance == outcome # "accepted"
NoEndpointMutationRejection == ~(/\ outcome = "rejected"
    /\ SourceBound /\ ExpectedFacts(capturedInputs["spec"]) = candidateFacts
    /\ ExpectedConnections(capturedInputs["hdl"]) # candidateConnections
    /\ Cardinality(candidateConnections) = Cardinality(ExpectedConnections(capturedInputs["hdl"])))
NoOutOfDomainChoiceRejection == ~(/\ outcome = "rejected"
    /\ SourceBound /\ ExpectedFacts(capturedInputs["spec"]) = candidateFacts
    /\ ExpectedConnections(capturedInputs["hdl"]) = candidateConnections
    /\ candidateChoice \notin Permitted(capturedInputs["constraints"]))
NoStaleSpecRejection == ~(/\ outcome = "input_error"
    /\ currentInputs["hdl"] = capturedInputs["hdl"]
    /\ currentInputs["constraints"] = capturedInputs["constraints"]
    /\ parsedTcl = capturedInputs["constraints"]
    /\ (currentInputs["spec"] # capturedInputs["spec"] \/ parsedSpec # capturedInputs["spec"]))
NoStaleTclRejection == ~(/\ outcome = "input_error"
    /\ currentInputs["hdl"] = capturedInputs["hdl"]
    /\ currentInputs["spec"] = capturedInputs["spec"]
    /\ parsedSpec = capturedInputs["spec"]
    /\ (currentInputs["constraints"] # capturedInputs["constraints"] \/ parsedTcl # capturedInputs["constraints"]))
=============================================================================
