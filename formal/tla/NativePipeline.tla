-------------------------- MODULE NativePipeline --------------------------
\* Native successor contract, not a proof that the historical intent solver,
\* expansion or Wasm implementation survives. Candidate and decision are separate.
EXTENDS Naturals, FiniteSets, Sequences
VARIABLES input, candidate, decision
vars == <<input, candidate, decision>>
Kinds == {"VerilogProject", "StructuralJson", "SavedModelJson", "Yaml", "Star", "Preview"}
NativeKinds == {"VerilogProject", "StructuralJson", "SavedModelJson"}
Facts == {"manifest", "source", "specifications", "constraints"}
Pairs == {<<"a", "b">>, <<"c", "d">>}
Inputs == [kind: Kinds, schema: BOOLEAN, exact: BOOLEAN]
Candidates == [captured: SUBSET Facts, pairs: SUBSET Pairs,
    unique: BOOLEAN, complete: BOOLEAN, selected: {0,1}, rank: [0..1 -> 0..1]]
Init == /\ input \in Inputs
        /\ candidate = CHOOSE c \in Candidates : TRUE
        /\ decision = "Unproposed"
Propose == /\ decision = "Unproposed"
           /\ \E c \in Candidates: candidate' = c
           /\ decision' = "Pending"
           /\ UNCHANGED input
Admissible == /\ input.kind \in NativeKinds
              /\ input.schema /\ input.exact
              /\ candidate.captured = Facts
              /\ candidate.pairs = Pairs /\ candidate.unique
              /\ candidate.complete
              /\ \A i \in 0..1: candidate.rank[candidate.selected] <= candidate.rank[i]
              /\ (candidate.rank[0] = candidate.rank[1] => candidate.selected = 0)
Decide == /\ decision = "Pending"
          /\ decision' = IF Admissible THEN "Accepted" ELSE "Rejected"
          /\ UNCHANGED <<input,candidate>>
Next == Propose \/ Decide
Spec == Init /\ [][Next]_vars
NativeAdmission == decision = "Accepted" =>
    /\ input.kind \in {"VerilogProject", "StructuralJson", "SavedModelJson"}
    /\ input.schema /\ input.exact
NativeCapturedSource == decision = "Accepted" =>
    candidate.captured = {"manifest", "source", "specifications", "constraints"}
NativeAttachmentBijection == decision = "Accepted" =>
    /\ candidate.pairs = {<<"a", "b">>, <<"c", "d">>}
    /\ candidate.unique
NativeRankLeastComplete == decision = "Accepted" =>
    /\ candidate.complete
    /\ candidate.rank[candidate.selected] =
        IF candidate.rank[0] <= candidate.rank[1] THEN candidate.rank[0] ELSE candidate.rank[1]
    /\ (candidate.rank[0] = candidate.rank[1] => candidate.selected = 0)
NativePreviewCannotPublish == decision = "Accepted" => input.kind # "Preview"
=============================================================================
