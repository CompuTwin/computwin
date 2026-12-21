---------------------------- MODULE CompuTwinPRD ----------------------------
\* CompuTwin executable product-requirements oracle.
\*
\* This is a refinement contract, not a second Rust implementation.  Every
\* transform first publishes an untrusted candidate.  A separate decision
\* action validates the candidate's finite relations or rejects it.  The model
\* deliberately explores corrupted identity, hierarchy, edge, lane, receipt,
\* plan-binding, artifact-digest, and viewer candidates; invalid candidates
\* cannot become checked inputs to a later stage.

EXTENDS Naturals, FiniteSets, Sequences, TLC

CONSTANTS
    Entities,          \* bounded semantic identities/connectors/domain members
    CapacityChoices,   \* aggregate transceiver rates in Gbps
    PairChoices        \* active Tx/Rx pair counts per connector face

ASSUME /\ Cardinality(Entities) = 2
       /\ CapacityChoices \subseteq (Nat \ {0})
       /\ PairChoices \subseteq Nat

CoreStages == {
    "Bytes", "Intent", "Resolved", "StructuralSpec", "FabricDef",
    "MaterializedView", "GraphIR"
}
OutputStages == {
    "Analysis", "Plan", "Artifacts", "Viewer", "PortablePreview",
    "ReleaseEvidence"
}
Stages == CoreStages \cup OutputStages

DecisionStages == {
    "Intent", "Resolved", "StructuralSpec", "FabricDef",
    "MaterializedView", "GraphIR", "Analysis", "Plan", "Artifacts", "Viewer",
    "ReleaseEvidence"
}
TrustStages == {"Intent", "FabricDef", "MaterializedView", "GraphIR", "Plan"}
Layers == {"External", "L0", "L1", "L2", "L3", "L4"}
StageOrNone == Stages \cup {"None", "Root"}

Actions == {
    "Init", "DecodeCandidate", "ResolveCandidate", "ResolvePortablePreview",
    "ElaborateCandidate", "ExpandCandidate", "RecordExactMedium",
    "RecordGuidedHypothesis", "ConfirmHypothesis", "MaterializeCandidate",
    "LowerGraphCandidate", "AnalyzeCandidate", "ReconcileCandidate",
    "EmitArtifactCandidate", "ServeViewerCandidate", "AssessReleaseCandidate",
    "ValidateCandidate", "RejectCandidate"
}

Mediums == {"Unknown", "Fiber", "CopperDac", "CopperNvlink"}
MediumSources == {"None", "Authored", "Observed", "Hypothesis", "Confirmed"}
Scopes == {"None", "Global", "ExplicitDomains"}
AnalysisModes == {"None", "Exact", "Approximate"}
PricingModes == {"None", "Unpriced", "Exact"}

PlanBindingFields == {
    "DesiredGraph", "ObservedSnapshot", "Lens", "Scope",
    "EvidencePolicy", "Approval"
}
ArtifactInputFields == {
    "MaterializedReceipt", "CatalogDigests", "PolicyDigests", "PlanReceipt"
}
CanonicalGateFields == {
    "GateRust", "GateTLA", "GateDiag", "GateGuidedImport", "GateBugRegressions",
    "GateDesktopUnit", "GateDesktopRuntime", "GateWasmBuild", "GateDesktopPackage"
}

StageWriter == [stage \in Stages |->
    CASE stage = "Bytes"            -> "External"
      [] stage = "Intent"           -> "L3"
      [] stage = "Resolved"         -> "L1"
      [] stage = "StructuralSpec"   -> "L1"
      [] stage = "FabricDef"        -> "L1"
      [] stage = "MaterializedView" -> "L1"
      [] stage = "GraphIR"          -> "L1"
      [] stage = "Analysis"         -> "L2"
      [] stage = "Plan"             -> "L2"
      [] stage = "Artifacts"        -> "L3"
      [] stage = "Viewer"           -> "L4"
      [] stage = "PortablePreview"    -> "L4"
      [] stage = "ReleaseEvidence"  -> "L4"]

AuthoritativeEdges ==
    {pair \in (Entities \X Entities) : pair[1] # pair[2]}

Anchor == CHOOSE entity \in Entities : TRUE
Other == CHOOSE entity \in Entities : entity # Anchor
GlobalDomainMap == [entity \in Entities |-> Anchor]
ExplicitDomainMap == [entity \in Entities |-> entity]
EmptyStageSetMap == [stage \in Stages |-> {}]
EmptyStageTextMap == [stage \in Stages |-> "None"]
UnknownMediumMap == [entity \in Entities |-> "Unknown"]
NoMediumSourceMap == [entity \in Entities |-> "None"]
DigestTokens == {
    "None", "BytesDigest", "IntentDigest", "ResolvedDigest",
    "StructuralDigest", "FabricDigest", "MaterializedDigest",
    "GraphDigest", "AnalysisDigest", "PlanDigest", "ArtifactDigest",
    "ViewerDigest", "ReleaseDigest", "ObservedDigest", "LensDigest",
    "ScopeDigest", "EvidencePolicyDigest", "ApprovalDigest",
    "CatalogDigest", "PolicyDigest", "StaleDigest", "WrongBytesDigest"
}
ExpectedReceiptDigest(stage) ==
    CASE stage = "Bytes"            -> "BytesDigest"
      [] stage = "Intent"           -> "IntentDigest"
      [] stage = "Resolved"         -> "ResolvedDigest"
      [] stage = "StructuralSpec"   -> "StructuralDigest"
      [] stage = "FabricDef"        -> "FabricDigest"
      [] stage = "MaterializedView" -> "MaterializedDigest"
      [] stage = "GraphIR"          -> "GraphDigest"
      [] stage = "Analysis"         -> "AnalysisDigest"
      [] stage = "Plan"             -> "PlanDigest"
      [] stage = "Artifacts"        -> "ArtifactDigest"
      [] stage = "Viewer"           -> "ViewerDigest"
      [] stage = "ReleaseEvidence"  -> "ReleaseDigest"
      [] OTHER                       -> "None"
ExpectedPlanBindings == [field \in PlanBindingFields |->
    CASE field = "DesiredGraph"     -> "GraphDigest"
      [] field = "ObservedSnapshot" -> "ObservedDigest"
      [] field = "Lens"             -> "LensDigest"
      [] field = "Scope"            -> "ScopeDigest"
      [] field = "EvidencePolicy"   -> "EvidencePolicyDigest"
      [] field = "Approval"         -> "ApprovalDigest"]
StalePlanBindings == [ExpectedPlanBindings EXCEPT
    !["DesiredGraph"] = "StaleDigest"]
RequiredArtifactFields(usePlan) ==
    {"MaterializedReceipt", "CatalogDigests", "PolicyDigests"}
    \cup (IF usePlan THEN {"PlanReceipt"} ELSE {})
ExpectedArtifactInputs(usePlan) ==
    {<<field,
        CASE field = "MaterializedReceipt" -> "MaterializedDigest"
          [] field = "CatalogDigests"      -> "CatalogDigest"
          [] field = "PolicyDigests"       -> "PolicyDigest"
          [] field = "PlanReceipt"         -> "PlanDigest">> :
        field \in RequiredArtifactFields(usePlan)}
\* -------------------------------------------------------------------------
\* Typed hierarchy (RT-ARCH-071). Parent, kind, owner, sibling order and
\* traversal order are separately named facts carried by every stored row.
\* Storage is a sequence whose row order is spelling, not evidence: the
\* validator derives each fact from the row naming that node, never from the
\* row position, a set enumeration, or the node's string spelling.
\* The authored first sibling is HZulu; HAlpha (alphabetically first) is
\* second, so any accidental lexical/storage ordering is observable.
HierarchyNodes == {"HRack", "HZulu", "HAlpha"}
NoParent == "HNone"
HierarchyKinds == {"Rack", "Device"}
HierarchyFields == {"parent", "kind", "owner", "sibling", "traversal"}
HierarchyStages == {"StructuralSpec", "FabricDef", "MaterializedView", "GraphIR"}
CanonicalParent == [n \in HierarchyNodes |-> IF n = "HRack" THEN NoParent ELSE "HRack"]
CanonicalKind == [n \in HierarchyNodes |-> IF n = "HRack" THEN "Rack" ELSE "Device"]
CanonicalOwner == [n \in HierarchyNodes |-> IF n = "HAlpha" THEN Other ELSE Anchor]
CanonicalSibling == [n \in HierarchyNodes |-> IF n = "HAlpha" THEN 1 ELSE 0]

\* Proper ancestors under a parent function; fuel bounds malformed cycles.
RECURSIVE AncestorsWithin(_, _, _)
AncestorsWithin(par, n, fuel) ==
    IF fuel = 0 \/ par[n] \notin DOMAIN par THEN {}
    ELSE {par[n]} \cup AncestorsWithin(par, par[n], fuel - 1)
Ancestors(par, n) == AncestorsWithin(par, n, Cardinality(DOMAIN par))
AncestorsOrSelf(par, n) == {n} \cup Ancestors(par, n)

\* Canonical parent/sibling preorder: an ancestor precedes its descendants;
\* otherwise the first differing sibling pair on the two ancestor chains
\* decides. Roots are siblings under NoParent.
PreorderBefore(par, sib, m, n) ==
    \/ m \in Ancestors(par, n)
    \/ \E am \in AncestorsOrSelf(par, m), an \in AncestorsOrSelf(par, n) :
          /\ am # an
          /\ par[am] = par[an]
          /\ sib[am] < sib[an]
PreorderPosition(par, sib, n) ==
    Cardinality({m \in DOMAIN par : m # n /\ PreorderBefore(par, sib, m, n)})
\* Traversal order is derived from typed parent plus sibling facts only.
CanonicalTraversal ==
    [n \in HierarchyNodes |-> PreorderPosition(CanonicalParent, CanonicalSibling, n)]

HierarchyRowUniverse == [
    node: HierarchyNodes, parent: HierarchyNodes \cup {NoParent},
    kind: HierarchyKinds, owner: Entities,
    sibling: 0..Cardinality(HierarchyNodes),
    traversal: 0..Cardinality(HierarchyNodes)
]
HierarchyRow(n, sib, trav) == [
    node |-> n, parent |-> CanonicalParent[n], kind |-> CanonicalKind[n],
    owner |-> CanonicalOwner[n], sibling |-> sib[n], traversal |-> trav[n]
]
DeclarationStorage == <<"HRack", "HZulu", "HAlpha">>
\* Reversed storage puts HAlpha first although it is the second sibling.
ReversedStorage == <<"HAlpha", "HZulu", "HRack">>
StorageOrders == {DeclarationStorage, ReversedStorage}
StoredRows(order, sib, trav) ==
    [i \in 1..Len(order) |-> HierarchyRow(order[i], sib, trav)]
WithoutRoot(order) == SelectSeq(order, LAMBDA n : n # "HRack")
\* Order-only corruptions keep identity, parent, kind and owner complete.
SiblingOnlySwap == [CanonicalSibling EXCEPT !["HZulu"] = 1, !["HAlpha"] = 0]
TraversalOnlySwap == [CanonicalTraversal EXCEPT !["HZulu"] = 2, !["HAlpha"] = 1]
HierarchyCorruptions == {"None", "DropRow", "SiblingSwap", "TraversalSwap"}
ElaboratedRows(order, corruption) ==
    CASE corruption = "DropRow" ->
            StoredRows(WithoutRoot(order), CanonicalSibling, CanonicalTraversal)
      [] corruption = "SiblingSwap" ->
            StoredRows(order, SiblingOnlySwap, CanonicalTraversal)
      [] corruption = "TraversalSwap" ->
            StoredRows(order, CanonicalSibling, TraversalOnlySwap)
      [] OTHER -> StoredRows(order, CanonicalSibling, CanonicalTraversal)

\* Validator-side derivations: facts are looked up by exact node identity.
RowNodes(rows) == {rows[i].node : i \in DOMAIN rows}
RowsHaveUniqueNodes(rows) ==
    \A i, j \in DOMAIN rows : rows[i].node = rows[j].node => i = j
RowFor(rows, n) == rows[CHOOSE i \in DOMAIN rows : rows[i].node = n]
HierarchyFacts(rows) ==
    [n \in RowNodes(rows) |-> [f \in HierarchyFields |-> RowFor(rows, n)[f]]]
Children(rows, p) == {n \in RowNodes(rows) : RowFor(rows, n).parent = p}

HierarchyIdentityComplete(rows) ==
    /\ RowsHaveUniqueNodes(rows)
    /\ RowNodes(rows) = HierarchyNodes
    /\ \A n \in HierarchyNodes :
        /\ RowFor(rows, n).parent = CanonicalParent[n]
        /\ RowFor(rows, n).kind = CanonicalKind[n]
        /\ RowFor(rows, n).owner = CanonicalOwner[n]

\* Sibling order: unique and contiguous under every exact parent (including
\* the root set) and equal to the authored sibling fact.
SiblingOrderFacts(rows) ==
    /\ \A p \in {NoParent} \cup RowNodes(rows) :
        {RowFor(rows, n).sibling : n \in Children(rows, p)}
            = 0..(Cardinality(Children(rows, p)) - 1)
    /\ \A n \in RowNodes(rows) : RowFor(rows, n).sibling = CanonicalSibling[n]

\* Traversal order: globally unique and contiguous, and equal to the
\* canonical preorder derived from typed parent and sibling facts.
TraversalOrderFacts(rows) ==
    /\ {RowFor(rows, n).traversal : n \in RowNodes(rows)}
            = 0..(Cardinality(RowNodes(rows)) - 1)
    /\ \A n \in RowNodes(rows) : RowFor(rows, n).traversal = CanonicalTraversal[n]

\* Storage permutation is semantically inert: both stored spellings denote
\* the same typed hierarchy. TLC evaluates this when the model loads.
ASSUME HierarchyFacts(StoredRows(DeclarationStorage, CanonicalSibling, CanonicalTraversal))
     = HierarchyFacts(StoredRows(ReversedStorage, CanonicalSibling, CanonicalTraversal))
ASSUME CanonicalTraversal = ("HRack" :> 0 @@ "HZulu" :> 1 @@ "HAlpha" :> 2)
CanonicalPortOwnership == {<<entity, entity>> : entity \in Entities}
CanonicalInternalForwarding == AuthoritativeEdges
CableIds == {"CableA", "CableB"}
CanonicalPhysicalCables == {
    <<cable, Anchor, Other>> : cable \in CableIds
}
PhysicalCableUniverse == CableIds \X Entities \X Entities
CanonicalConnectorPairs == {<<Anchor, Other>>, <<Other, Anchor>>}

\* Authored hard constraints (RT-ARCH-039). The strict schema accepts exactly
\* one enforced field, max_hop_count >= 1. A zero bound and any formerly
\* accepted hard-looking field (bisection, power, ...) are rejected at decode.
AuthoredConstraintInputs == {"None", "MaxHop", "MaxHopZero", "UnsupportedField"}
SupportedConstraintInputs == {"None", "MaxHop"}
MaxHopBound == 1
AuthoredMaxHop(input) == IF input = "MaxHop" THEN MaxHopBound ELSE 0
Unbounded == 99

\* Reachability-scope source (RT-ARCH-002). Intent-backed resolved isolation
\* facts and structure `compute_reachability_domains` either declare explicit
\* domains or omit them. Omission is an explicit Global obligation; observed
\* connected components can never supply domains.
ScopeSources == {"None", "DeclaredDomains", "OmittedDomains"}
ScopeForSource(source) ==
    IF source = "DeclaredDomains" THEN "ExplicitDomains" ELSE "Global"

GraphPersistenceFields == {"FormatVersion", "TypedIdentity", "TypedHierarchy", "ScopeContract"}
SimulationEvidenceFields == {
    "Seed", "TypedEvent", "TimingPolicy", "AggregationWindow",
    "ReachabilityDomain", "SourceGraphDigest"
}

VARIABLES
    produced, checked, rejected,
    writer, sourceStage, receiptParent, receiptDigest, sourceReceiptDigest,
    identities, hierarchyRows, stageEdges, physicalCables,
    entryDocumentKind, catalogDigest, authoredHardConstraint, boundMaxHop,
    laneCapacity, facePairsA, facePairsB,
    laneRateNumerator, laneRateDenominator,
    matedConnectors, connectorMedium, connectorMediumSource,
    guidedHypotheses,
    reachabilityScope, domainOf, declaredScopeSource,
    graphPersistedScope, graphPersistedEvidence,
    completePortDefs, connectorPairs, internalForwardingTyped,
    analysisMode, samplePopulation, sampledPopulation, scaledEstimate,
    nMinusOneClaim, simulationEvidence,
    planBindings, reconciliationPartitions, workspaceEvidence, applyEffect,
    artifactUsesPlan, artifactInputDigests, artifactByteDigest,
    artifactEvidence, pricingMode, priceMinorUnits, currencyExponent,
    viewerReadOnly, viewerLocal, viewerClaimsOnlyEvidence, viewerIdentityExact,
    previewCapabilityValidated,
    scaleTopologySize, scaleHardwareBound,
    scaleMemoryMeasured, scaleMemoryLimit,
    scaleBuildMeasured, scaleBuildLimit,
    scaleLoadMeasured, scaleLoadLimit, gateResults,
    previewInference,
    lastAction

vars == <<
    produced, checked, rejected,
    writer, sourceStage, receiptParent, receiptDigest, sourceReceiptDigest,
    identities, hierarchyRows, stageEdges, physicalCables,
    entryDocumentKind, catalogDigest, authoredHardConstraint, boundMaxHop,
    laneCapacity, facePairsA, facePairsB,
    laneRateNumerator, laneRateDenominator,
    matedConnectors, connectorMedium, connectorMediumSource,
    guidedHypotheses,
    reachabilityScope, domainOf, declaredScopeSource,
    graphPersistedScope, graphPersistedEvidence,
    completePortDefs, connectorPairs, internalForwardingTyped,
    analysisMode, samplePopulation, sampledPopulation, scaledEstimate,
    nMinusOneClaim, simulationEvidence,
    planBindings, reconciliationPartitions, workspaceEvidence, applyEffect,
    artifactUsesPlan, artifactInputDigests, artifactByteDigest,
    artifactEvidence, pricingMode, priceMinorUnits, currencyExponent,
    viewerReadOnly, viewerLocal, viewerClaimsOnlyEvidence, viewerIdentityExact,
    previewCapabilityValidated,
    scaleTopologySize, scaleHardwareBound,
    scaleMemoryMeasured, scaleMemoryLimit,
    scaleBuildMeasured, scaleBuildLimit,
    scaleLoadMeasured, scaleLoadLimit, gateResults,
    previewInference,
    lastAction
>>

receiptBindingVars == <<receiptDigest, sourceReceiptDigest>>
ingestContractVars == <<entryDocumentKind, catalogDigest, authoredHardConstraint>>
physicalContractVars == <<physicalCables, connectorPairs, boundMaxHop>>
scopeContractVars == <<declaredScopeSource, graphPersistedScope, graphPersistedEvidence>>
analysisContractVars == <<nMinusOneClaim, simulationEvidence>>
planContractVars == <<reconciliationPartitions, workspaceEvidence, applyEffect>>
artifactContractVars == <<artifactEvidence, priceMinorUnits, currencyExponent>>
viewerContractVars == <<viewerIdentityExact, previewCapabilityValidated>>
releaseContractVars == <<
    scaleTopologySize, scaleHardwareBound,
    scaleMemoryMeasured, scaleMemoryLimit,
    scaleBuildMeasured, scaleBuildLimit,
    scaleLoadMeasured, scaleLoadLimit, gateResults
>>

Init ==
    \E mated \in {{}, Entities}, constraintInput \in AuthoredConstraintInputs :
        /\ produced = {"Bytes"}
        /\ checked = {"Bytes"}
        /\ rejected = {}
        /\ writer = [stage \in Stages |->
            IF stage = "Bytes" THEN "External" ELSE "None"]
        /\ sourceStage = EmptyStageTextMap
        /\ receiptParent = EmptyStageTextMap
        /\ receiptDigest = [stage \in Stages |->
            IF stage = "Bytes" THEN "BytesDigest" ELSE "None"]
        /\ sourceReceiptDigest = [stage \in Stages |-> "None"]
        /\ identities = EmptyStageSetMap
        /\ hierarchyRows = [stage \in Stages |-> <<>>]
        /\ stageEdges = EmptyStageSetMap
        /\ physicalCables = [stage \in Stages |-> {}]
        /\ entryDocumentKind = "None"
        /\ catalogDigest = "None"
        /\ authoredHardConstraint = constraintInput
        /\ boundMaxHop = 0
        /\ laneCapacity = 0
        /\ facePairsA = 0
        /\ facePairsB = 0
        /\ laneRateNumerator = 0
        /\ laneRateDenominator = 0
        /\ matedConnectors = mated
        /\ connectorMedium = UnknownMediumMap
        /\ connectorMediumSource = NoMediumSourceMap
        /\ guidedHypotheses = {}
        /\ reachabilityScope = "None"
        /\ domainOf = GlobalDomainMap
        /\ declaredScopeSource = "None"
        /\ graphPersistedScope = "None"
        /\ graphPersistedEvidence = {}
        /\ completePortDefs = {}
        /\ connectorPairs = {}
        /\ internalForwardingTyped = {}
        /\ analysisMode = "None"
        /\ samplePopulation = 0
        /\ sampledPopulation = 0
        /\ scaledEstimate = FALSE
        /\ nMinusOneClaim = FALSE
        /\ simulationEvidence = {}
        /\ planBindings = ExpectedPlanBindings
        /\ reconciliationPartitions = {}
        /\ workspaceEvidence = {}
        /\ applyEffect = "None"
        /\ artifactUsesPlan = FALSE
        /\ artifactInputDigests = {}
        /\ artifactByteDigest = "None"
        /\ artifactEvidence = {}
        /\ pricingMode = "None"
        /\ priceMinorUnits = 0
        /\ currencyExponent = 0
        /\ viewerReadOnly = FALSE
        /\ viewerLocal = FALSE
        /\ viewerClaimsOnlyEvidence = FALSE
        /\ viewerIdentityExact = FALSE
        /\ previewCapabilityValidated = FALSE
        /\ scaleTopologySize = 0
        /\ scaleHardwareBound = FALSE
        /\ scaleMemoryMeasured = 0
        /\ scaleMemoryLimit = 0
        /\ scaleBuildMeasured = 0
        /\ scaleBuildLimit = 0
        /\ scaleLoadMeasured = 0
        /\ scaleLoadLimit = 0
        /\ gateResults = [field \in CanonicalGateFields |-> FALSE]
        /\ previewInference = {}
        /\ lastAction = "Init"

\* Strict decoding may produce either a faithful candidate or a malformed one.
\* Only ValidateCandidate can promote the faithful relation.
DecodeCandidate ==
    /\ "Bytes" \in checked
    /\ "Intent" \notin produced
    /\ \E corruptCandidate \in BOOLEAN :
        /\ produced' = produced \cup {"Intent"}
        /\ writer' = [writer EXCEPT !["Intent"] = "L3"]
        /\ sourceStage' = [sourceStage EXCEPT !["Intent"] = "Bytes"]
        /\ sourceReceiptDigest' = [sourceReceiptDigest EXCEPT
            !["Intent"] = receiptDigest["Bytes"]]
        /\ entryDocumentKind' = IF corruptCandidate THEN "StandaloneStar" ELSE "Yaml"
        /\ identities' = [identities EXCEPT
            !["Intent"] = IF corruptCandidate THEN Entities \ {Anchor} ELSE Entities]
        /\ stageEdges' = [stageEdges EXCEPT
            !["Intent"] = IF corruptCandidate THEN {} ELSE AuthoritativeEdges]
    /\ lastAction' = "DecodeCandidate"
    /\ UNCHANGED <<receiptDigest, catalogDigest, authoredHardConstraint>>
    /\ UNCHANGED <<physicalContractVars, scopeContractVars, analysisContractVars,
        planContractVars, artifactContractVars, viewerContractVars,
        releaseContractVars>>
    /\ UNCHANGED <<checked, rejected, receiptParent, hierarchyRows,
        laneCapacity, facePairsA, facePairsB, laneRateNumerator,
        laneRateDenominator, matedConnectors, connectorMedium,
        connectorMediumSource, guidedHypotheses, reachabilityScope, domainOf,
        completePortDefs, internalForwardingTyped, analysisMode,
        samplePopulation, sampledPopulation, scaledEstimate, planBindings,
        artifactUsesPlan, artifactInputDigests, artifactByteDigest,
        pricingMode, viewerReadOnly, viewerLocal, viewerClaimsOnlyEvidence,
        previewInference>>

ResolveCandidate ==
    /\ "Intent" \in checked
    /\ "Resolved" \notin produced
    /\ \E capacity \in CapacityChoices,
          a \in PairChoices,
          b \in PairChoices,
          source \in {"DeclaredDomains", "OmittedDomains"},
          scopeMode \in {"FromDeclaredSource", "FromObservedComponents"},
          corruptCandidate \in BOOLEAN :
        /\ a + b > 0
        /\ produced' = produced \cup {"Resolved"}
        /\ writer' = [writer EXCEPT !["Resolved"] = "L1"]
        /\ sourceStage' = [sourceStage EXCEPT !["Resolved"] = "Intent"]
        /\ sourceReceiptDigest' = [sourceReceiptDigest EXCEPT
            !["Resolved"] = receiptDigest["Intent"]]
        /\ identities' = [identities EXCEPT
            !["Resolved"] = identities["Intent"]]
        /\ stageEdges' = [stageEdges EXCEPT
            !["Resolved"] = stageEdges["Intent"]]
        /\ laneCapacity' = capacity
        /\ facePairsA' = a
        /\ facePairsB' = b
        /\ laneRateNumerator' = capacity
        /\ laneRateDenominator' =
            IF corruptCandidate THEN a + b + 1 ELSE a + b
        \* The forged FromObservedComponents producer treats each observed
        \* singleton component as a permitted domain although the source
        \* omitted domains; for a declared source both modes coincide.
        /\ LET scope == IF scopeMode = "FromObservedComponents"
                        THEN "ExplicitDomains" ELSE ScopeForSource(source)
           IN /\ reachabilityScope' = scope
              /\ domainOf' = IF scope = "Global" THEN GlobalDomainMap ELSE ExplicitDomainMap
        /\ declaredScopeSource' = source
        /\ catalogDigest' = "CatalogDigest"
    /\ lastAction' = "ResolveCandidate"
    /\ UNCHANGED <<receiptDigest, entryDocumentKind, authoredHardConstraint,
        graphPersistedScope, graphPersistedEvidence>>
    /\ UNCHANGED <<physicalContractVars, analysisContractVars,
        planContractVars, artifactContractVars, viewerContractVars,
        releaseContractVars>>
    /\ UNCHANGED <<checked, rejected, receiptParent, hierarchyRows,
        matedConnectors, connectorMedium, connectorMediumSource,
        guidedHypotheses, completePortDefs, internalForwardingTyped,
        analysisMode, samplePopulation, sampledPopulation, scaledEstimate,
        planBindings, artifactUsesPlan, artifactInputDigests,
        artifactByteDigest, pricingMode, viewerReadOnly, viewerLocal,
        viewerClaimsOnlyEvidence, previewInference>>

\* Portable arithmetic is an explicit, non-authoritative preview and cannot
\* produce a Resolved witness.
ResolvePortablePreview ==
    /\ "Intent" \in checked
    /\ "PortablePreview" \notin produced
    /\ produced' = produced \cup {"PortablePreview"}
    /\ writer' = [writer EXCEPT !["PortablePreview"] = "L4"]
    /\ sourceStage' = [sourceStage EXCEPT !["PortablePreview"] = "Intent"]
    /\ sourceReceiptDigest' = [sourceReceiptDigest EXCEPT
        !["PortablePreview"] = receiptDigest["Intent"]]
    /\ previewInference' = {"ArithmeticSizing", "PresentationLayout"}
    /\ previewCapabilityValidated' = TRUE
    /\ lastAction' = "ResolvePortablePreview"
    /\ UNCHANGED <<receiptDigest, ingestContractVars, physicalContractVars, scopeContractVars,
        analysisContractVars, planContractVars, artifactContractVars,
        viewerIdentityExact, releaseContractVars>>
    /\ UNCHANGED <<checked, rejected, receiptParent, identities,
        hierarchyRows, stageEdges, laneCapacity, facePairsA, facePairsB,
        laneRateNumerator, laneRateDenominator, matedConnectors,
        connectorMedium, connectorMediumSource, guidedHypotheses,
        reachabilityScope, domainOf, completePortDefs,
        internalForwardingTyped, analysisMode, samplePopulation,
        sampledPopulation, scaledEstimate, planBindings, artifactUsesPlan,
        artifactInputDigests, artifactByteDigest, pricingMode,
        viewerReadOnly, viewerLocal, viewerClaimsOnlyEvidence>>

ElaborateCandidate ==
    /\ "Resolved" \in checked
    /\ "StructuralSpec" \notin produced
    /\ \E corruption \in HierarchyCorruptions, storage \in StorageOrders :
        /\ produced' = produced \cup {"StructuralSpec"}
        /\ writer' = [writer EXCEPT !["StructuralSpec"] = "L1"]
        /\ sourceStage' = [sourceStage EXCEPT !["StructuralSpec"] = "Resolved"]
        /\ sourceReceiptDigest' = [sourceReceiptDigest EXCEPT
            !["StructuralSpec"] = receiptDigest["Resolved"]]
        /\ identities' = [identities EXCEPT !["StructuralSpec"] =
            IF corruption = "DropRow" THEN identities["Resolved"] \ {Anchor}
            ELSE identities["Resolved"]]
        /\ hierarchyRows' = [hierarchyRows EXCEPT
            !["StructuralSpec"] = ElaboratedRows(storage, corruption)]
        /\ stageEdges' = [stageEdges EXCEPT
            !["StructuralSpec"] = stageEdges["Resolved"]]
    /\ lastAction' = "ElaborateCandidate"
    /\ UNCHANGED <<receiptDigest, ingestContractVars, physicalContractVars, scopeContractVars,
        analysisContractVars, planContractVars, artifactContractVars,
        viewerContractVars, releaseContractVars>>
    /\ UNCHANGED <<checked, rejected, receiptParent, laneCapacity,
        facePairsA, facePairsB, laneRateNumerator, laneRateDenominator,
        matedConnectors, connectorMedium, connectorMediumSource,
        guidedHypotheses, reachabilityScope, domainOf, completePortDefs,
        internalForwardingTyped, analysisMode, samplePopulation,
        sampledPopulation, scaledEstimate, planBindings, artifactUsesPlan,
        artifactInputDigests, artifactByteDigest, pricingMode,
        viewerReadOnly, viewerLocal, viewerClaimsOnlyEvidence,
        previewInference>>

ExpandCandidate ==
    /\ "StructuralSpec" \in checked
    /\ "FabricDef" \notin produced
    \* DropTopology loses relations; DropConstraint silently drops the authored
    \* max-hop obligation while every structural relation stays faithful.
    /\ \E corruption \in {"None", "DropTopology", "DropConstraint"} :
        /\ produced' = produced \cup {"FabricDef"}
        /\ writer' = [writer EXCEPT !["FabricDef"] = "L1"]
        /\ sourceStage' = [sourceStage EXCEPT !["FabricDef"] = "StructuralSpec"]
        /\ sourceReceiptDigest' = [sourceReceiptDigest EXCEPT
            !["FabricDef"] = receiptDigest["StructuralSpec"]]
        /\ identities' = [identities EXCEPT
            !["FabricDef"] = identities["StructuralSpec"]]
        /\ hierarchyRows' = [hierarchyRows EXCEPT
            !["FabricDef"] = hierarchyRows["StructuralSpec"]]
        /\ stageEdges' = [stageEdges EXCEPT !["FabricDef"] =
            IF corruption = "DropTopology" THEN {} ELSE stageEdges["StructuralSpec"]]
        /\ completePortDefs' =
            IF corruption = "DropTopology" THEN {} ELSE CanonicalPortOwnership
        /\ physicalCables' = [physicalCables EXCEPT !["FabricDef"] =
            IF corruption = "DropTopology"
            THEN CanonicalPhysicalCables \ {<<"CableB", Anchor, Other>>}
            ELSE CanonicalPhysicalCables]
        /\ connectorPairs' =
            IF corruption = "DropTopology" THEN {} ELSE CanonicalConnectorPairs
        /\ boundMaxHop' =
            IF corruption = "DropConstraint" THEN 0
            ELSE AuthoredMaxHop(authoredHardConstraint)
    /\ lastAction' = "ExpandCandidate"
    /\ UNCHANGED <<receiptDigest, ingestContractVars, scopeContractVars, analysisContractVars,
        planContractVars, artifactContractVars, viewerContractVars,
        releaseContractVars>>
    /\ UNCHANGED <<checked, rejected, receiptParent, laneCapacity,
        facePairsA, facePairsB, laneRateNumerator, laneRateDenominator,
        matedConnectors, connectorMedium, connectorMediumSource,
        guidedHypotheses, reachabilityScope, domainOf,
        internalForwardingTyped, analysisMode, samplePopulation,
        sampledPopulation, scaledEstimate, planBindings, artifactUsesPlan,
        artifactInputDigests, artifactByteDigest, pricingMode,
        viewerReadOnly, viewerLocal, viewerClaimsOnlyEvidence,
        previewInference>>

RecordExactMedium ==
    /\ "FabricDef" \in checked
    /\ "MaterializedView" \notin produced
    /\ matedConnectors # {}
    /\ \E exactMedium \in (Mediums \ {"Unknown"}),
          source \in {"Authored", "Observed"} :
        /\ connectorMedium' = [entity \in Entities |->
            IF entity \in matedConnectors THEN exactMedium ELSE connectorMedium[entity]]
        /\ connectorMediumSource' = [entity \in Entities |->
            IF entity \in matedConnectors THEN source ELSE connectorMediumSource[entity]]
    /\ lastAction' = "RecordExactMedium"
    /\ UNCHANGED <<receiptBindingVars, ingestContractVars,
        physicalContractVars, scopeContractVars, analysisContractVars, planContractVars,
        artifactContractVars, viewerContractVars, releaseContractVars>>
    /\ UNCHANGED <<produced, checked, rejected, writer, sourceStage,
        receiptParent, identities, hierarchyRows, stageEdges, laneCapacity,
        facePairsA, facePairsB, laneRateNumerator, laneRateDenominator,
        matedConnectors, guidedHypotheses, reachabilityScope, domainOf,
        completePortDefs, internalForwardingTyped, analysisMode,
        samplePopulation, sampledPopulation, scaledEstimate, planBindings,
        artifactUsesPlan, artifactInputDigests, artifactByteDigest,
        pricingMode, viewerReadOnly, viewerLocal, viewerClaimsOnlyEvidence,
        previewInference>>

RecordGuidedHypothesis ==
    /\ "FabricDef" \in checked
    /\ "MaterializedView" \notin produced
    /\ matedConnectors # {}
    /\ \E hypothesis \in (Mediums \ {"Unknown"}) :
        /\ connectorMedium' = [entity \in Entities |->
            IF entity \in matedConnectors THEN hypothesis ELSE connectorMedium[entity]]
        /\ connectorMediumSource' = [entity \in Entities |->
            IF entity \in matedConnectors THEN "Hypothesis"
            ELSE connectorMediumSource[entity]]
        /\ guidedHypotheses' = guidedHypotheses \cup {"CableMedium"}
    /\ lastAction' = "RecordGuidedHypothesis"
    /\ UNCHANGED <<receiptBindingVars, ingestContractVars,
        physicalContractVars, scopeContractVars, analysisContractVars, planContractVars,
        artifactContractVars, viewerContractVars, releaseContractVars>>
    /\ UNCHANGED <<produced, checked, rejected, writer, sourceStage,
        receiptParent, identities, hierarchyRows, stageEdges, laneCapacity,
        facePairsA, facePairsB, laneRateNumerator, laneRateDenominator,
        matedConnectors, reachabilityScope, domainOf, completePortDefs,
        internalForwardingTyped, analysisMode, samplePopulation,
        sampledPopulation, scaledEstimate, planBindings, artifactUsesPlan,
        artifactInputDigests, artifactByteDigest, pricingMode,
        viewerReadOnly, viewerLocal, viewerClaimsOnlyEvidence,
        previewInference>>

ConfirmHypothesis ==
    /\ "MaterializedView" \notin produced
    /\ \E entity \in matedConnectors : connectorMediumSource[entity] = "Hypothesis"
    /\ connectorMediumSource' = [entity \in Entities |->
        IF connectorMediumSource[entity] = "Hypothesis"
        THEN "Confirmed" ELSE connectorMediumSource[entity]]
    /\ lastAction' = "ConfirmHypothesis"
    /\ UNCHANGED <<receiptBindingVars, ingestContractVars,
        physicalContractVars, scopeContractVars, analysisContractVars, planContractVars,
        artifactContractVars, viewerContractVars, releaseContractVars>>
    /\ UNCHANGED <<produced, checked, rejected, writer, sourceStage,
        receiptParent, identities, hierarchyRows, stageEdges, laneCapacity,
        facePairsA, facePairsB, laneRateNumerator, laneRateDenominator,
        matedConnectors, connectorMedium, guidedHypotheses,
        reachabilityScope, domainOf, completePortDefs,
        internalForwardingTyped, analysisMode, samplePopulation,
        sampledPopulation, scaledEstimate, planBindings, artifactUsesPlan,
        artifactInputDigests, artifactByteDigest, pricingMode,
        viewerReadOnly, viewerLocal, viewerClaimsOnlyEvidence,
        previewInference>>

MaterializeCandidate ==
    /\ "FabricDef" \in checked
    /\ "MaterializedView" \notin produced
    /\ \E corruptCandidate \in BOOLEAN :
        /\ produced' = produced \cup {"MaterializedView"}
        /\ writer' = [writer EXCEPT !["MaterializedView"] = "L1"]
        /\ sourceStage' = [sourceStage EXCEPT !["MaterializedView"] = "FabricDef"]
        /\ sourceReceiptDigest' = [sourceReceiptDigest EXCEPT
            !["MaterializedView"] = receiptDigest["FabricDef"]]
        /\ identities' = [identities EXCEPT !["MaterializedView"] =
            IF corruptCandidate THEN identities["FabricDef"] \ {Anchor}
            ELSE identities["FabricDef"]]
        /\ hierarchyRows' = [hierarchyRows EXCEPT
            !["MaterializedView"] = hierarchyRows["FabricDef"]]
        /\ stageEdges' = [stageEdges EXCEPT
            !["MaterializedView"] = stageEdges["FabricDef"]]
        /\ physicalCables' = [physicalCables EXCEPT !["MaterializedView"] =
            IF corruptCandidate THEN {} ELSE physicalCables["FabricDef"]]
    /\ lastAction' = "MaterializeCandidate"
    /\ UNCHANGED <<receiptDigest, ingestContractVars, scopeContractVars, connectorPairs,
        boundMaxHop, analysisContractVars, planContractVars,
        artifactContractVars, viewerContractVars, releaseContractVars>>
    /\ UNCHANGED <<checked, rejected, receiptParent, laneCapacity,
        facePairsA, facePairsB, laneRateNumerator, laneRateDenominator,
        matedConnectors, connectorMedium, connectorMediumSource,
        guidedHypotheses, reachabilityScope, domainOf, completePortDefs,
        internalForwardingTyped, analysisMode, samplePopulation,
        sampledPopulation, scaledEstimate, planBindings, artifactUsesPlan,
        artifactInputDigests, artifactByteDigest, pricingMode,
        viewerReadOnly, viewerLocal, viewerClaimsOnlyEvidence,
        previewInference>>

CableConnects(cables, source, target, failed) ==
    \E cable \in (CableIds \ {failed}) :
        \/ <<cable, source, target>> \in cables
        \/ <<cable, target, source>> \in cables

ScopedReachability(cables) ==
    \A source \in Entities, target \in Entities :
        source # target /\ domainOf[source] = domainOf[target]
        => CableConnects(cables, source, target, "None")

NMinusOneWithinDomains(cables) ==
    \A failed \in CableIds,
       source \in Entities,
       target \in Entities :
        source # target /\ domainOf[source] = domainOf[target]
        => CableConnects(cables, source, target, failed)

\* Same-domain hop diameter of the bounded instance: every required pair is
\* one direct cable hop, otherwise the declared pair is unreachable.
HopDiameter(cables) ==
    IF ScopedReachability(cables) THEN 1 ELSE Unbounded

LowerGraphCandidate ==
    /\ "FabricDef" \in checked
    /\ "MaterializedView" \in (checked \cup rejected)
    /\ "GraphIR" \notin produced
    \* DropRelations loses edges/cables/forwarding. InferPersistedScope writes
    \* complete relations but persists a scope inferred from observed
    \* components instead of the declared contract.
    /\ \E corruption \in {"None", "DropRelations", "InferPersistedScope"} :
        /\ produced' = produced \cup {"GraphIR"}
        /\ writer' = [writer EXCEPT !["GraphIR"] = "L1"]
        /\ sourceStage' = [sourceStage EXCEPT !["GraphIR"] = "FabricDef"]
        /\ sourceReceiptDigest' = [sourceReceiptDigest EXCEPT
            !["GraphIR"] = receiptDigest["FabricDef"]]
        /\ identities' = [identities EXCEPT
            !["GraphIR"] = identities["FabricDef"]]
        /\ hierarchyRows' = [hierarchyRows EXCEPT
            !["GraphIR"] = hierarchyRows["FabricDef"]]
        /\ stageEdges' = [stageEdges EXCEPT !["GraphIR"] =
            IF corruption = "DropRelations" THEN {} ELSE stageEdges["FabricDef"]]
        /\ physicalCables' = [physicalCables EXCEPT !["GraphIR"] =
            IF corruption = "DropRelations" THEN {} ELSE physicalCables["FabricDef"]]
        /\ internalForwardingTyped' =
            IF corruption = "DropRelations" THEN {} ELSE CanonicalInternalForwarding
        /\ graphPersistedEvidence' = GraphPersistenceFields
        /\ graphPersistedScope' =
            IF corruption = "InferPersistedScope"
            THEN (IF reachabilityScope = "Global" THEN "ExplicitDomains" ELSE "Global")
            ELSE reachabilityScope
    /\ lastAction' = "LowerGraphCandidate"
    /\ UNCHANGED <<receiptDigest, ingestContractVars, connectorPairs,
        boundMaxHop, declaredScopeSource, analysisContractVars, planContractVars,
        artifactContractVars, viewerContractVars, releaseContractVars>>
    /\ UNCHANGED <<checked, rejected, receiptParent, laneCapacity,
        facePairsA, facePairsB, laneRateNumerator, laneRateDenominator,
        matedConnectors, connectorMedium, connectorMediumSource,
        guidedHypotheses, reachabilityScope, domainOf, completePortDefs, analysisMode,
        samplePopulation, sampledPopulation, scaledEstimate, planBindings,
        artifactUsesPlan, artifactInputDigests, artifactByteDigest,
        pricingMode, viewerReadOnly, viewerLocal,
        viewerClaimsOnlyEvidence, previewInference>>

AnalyzeCandidate ==
    /\ "GraphIR" \in checked
    /\ "Analysis" \notin produced
    /\ \E mode \in {"Exact", "Approximate"}, corruptCandidate \in BOOLEAN :
        /\ produced' = produced \cup {"Analysis"}
        /\ writer' = [writer EXCEPT !["Analysis"] = "L2"]
        /\ sourceStage' = [sourceStage EXCEPT !["Analysis"] = "GraphIR"]
        /\ sourceReceiptDigest' = [sourceReceiptDigest EXCEPT
            !["Analysis"] = receiptDigest["GraphIR"]]
        /\ analysisMode' = mode
        /\ samplePopulation' = Cardinality(Entities)
        /\ sampledPopulation' =
            IF mode = "Exact" THEN
                IF corruptCandidate THEN Cardinality(Entities) - 1
                ELSE Cardinality(Entities)
            ELSE Cardinality(Entities) - 1
        /\ scaledEstimate' = corruptCandidate
        /\ nMinusOneClaim' =
            IF corruptCandidate
            THEN ~NMinusOneWithinDomains(physicalCables["GraphIR"])
            ELSE NMinusOneWithinDomains(physicalCables["GraphIR"])
        /\ simulationEvidence' =
            IF corruptCandidate THEN {"Seed"} ELSE SimulationEvidenceFields
    /\ lastAction' = "AnalyzeCandidate"
    /\ UNCHANGED <<receiptDigest, ingestContractVars, physicalContractVars, scopeContractVars,
        planContractVars, artifactContractVars, viewerContractVars,
        releaseContractVars>>
    /\ UNCHANGED <<checked, rejected, receiptParent, identities,
        hierarchyRows, stageEdges, laneCapacity, facePairsA, facePairsB,
        laneRateNumerator, laneRateDenominator, matedConnectors,
        connectorMedium, connectorMediumSource, guidedHypotheses,
        reachabilityScope, domainOf, completePortDefs,
        internalForwardingTyped, planBindings, artifactUsesPlan,
        artifactInputDigests, artifactByteDigest, pricingMode,
        viewerReadOnly, viewerLocal, viewerClaimsOnlyEvidence,
        previewInference>>

ReconcileCandidate ==
    /\ "GraphIR" \in checked
    /\ "Analysis" \in (checked \cup rejected)
    /\ "Plan" \notin produced
    /\ \E corruptCandidate \in BOOLEAN :
        /\ produced' = produced \cup {"Plan"}
        /\ writer' = [writer EXCEPT !["Plan"] = "L2"]
        /\ sourceStage' = [sourceStage EXCEPT !["Plan"] = "GraphIR"]
        /\ sourceReceiptDigest' = [sourceReceiptDigest EXCEPT
            !["Plan"] = receiptDigest["GraphIR"]]
        /\ planBindings' =
            IF corruptCandidate THEN StalePlanBindings ELSE ExpectedPlanBindings
        /\ reconciliationPartitions' =
            IF corruptCandidate THEN {"Adds", "Removes"}
            ELSE {"Adds", "Removes", "Changes", "Matches"}
        /\ workspaceEvidence' =
            IF corruptCandidate THEN {"ContentAddressed"}
            ELSE {"VersionedCodec", "ContentAddressed", "ParentReceipt"}
        /\ applyEffect' = IF corruptCandidate THEN "None" ELSE "DryRunArtifact"
    /\ lastAction' = "ReconcileCandidate"
    /\ UNCHANGED <<receiptDigest, ingestContractVars, physicalContractVars, scopeContractVars,
        analysisContractVars, artifactContractVars, viewerContractVars,
        releaseContractVars>>
    /\ UNCHANGED <<checked, rejected, receiptParent, identities,
        hierarchyRows, stageEdges, laneCapacity, facePairsA, facePairsB,
        laneRateNumerator, laneRateDenominator, matedConnectors,
        connectorMedium, connectorMediumSource, guidedHypotheses,
        reachabilityScope, domainOf, completePortDefs,
        internalForwardingTyped, analysisMode, samplePopulation,
        sampledPopulation, scaledEstimate, artifactUsesPlan,
        artifactInputDigests, artifactByteDigest, pricingMode,
        viewerReadOnly, viewerLocal, viewerClaimsOnlyEvidence,
        previewInference>>

EmitArtifactCandidate ==
    /\ "MaterializedView" \in checked
    /\ "Plan" \in (checked \cup rejected)
    /\ "Artifacts" \notin produced
    /\ \E usePlan \in BOOLEAN,
          corruptCandidate \in BOOLEAN,
          price \in {"Unpriced", "Exact"} :
        /\ usePlan => "Plan" \in checked
        /\ produced' = produced \cup {"Artifacts"}
        /\ writer' = [writer EXCEPT !["Artifacts"] = "L3"]
        /\ sourceStage' = [sourceStage EXCEPT
            !["Artifacts"] = "MaterializedView"]
        /\ sourceReceiptDigest' = [sourceReceiptDigest EXCEPT
            !["Artifacts"] = receiptDigest["MaterializedView"]]
        /\ artifactUsesPlan' = usePlan
        /\ artifactInputDigests' =
            IF corruptCandidate THEN {<<"MaterializedReceipt", "StaleDigest">>}
            ELSE ExpectedArtifactInputs(usePlan)
        /\ artifactByteDigest' =
            IF corruptCandidate THEN "WrongBytesDigest" ELSE "ArtifactDigest"
        /\ artifactEvidence' =
            IF corruptCandidate THEN {"ScheduleDeclared"}
            ELSE {"AtomicOutputSet", "SafePathEncoding", "ContainmentChecked",
                  "ScheduleDeclared", "AllInputsBound"}
        /\ pricingMode' = price
        /\ priceMinorUnits' = IF price = "Exact" THEN 12345 ELSE 0
        /\ currencyExponent' = IF price = "Exact" THEN 3 ELSE 0
    /\ lastAction' = "EmitArtifactCandidate"
    /\ UNCHANGED <<receiptDigest, ingestContractVars, physicalContractVars, scopeContractVars,
        analysisContractVars, planContractVars, viewerContractVars,
        releaseContractVars>>
    /\ UNCHANGED <<checked, rejected, receiptParent, identities,
        hierarchyRows, stageEdges, laneCapacity, facePairsA, facePairsB,
        laneRateNumerator, laneRateDenominator, matedConnectors,
        connectorMedium, connectorMediumSource, guidedHypotheses,
        reachabilityScope, domainOf, completePortDefs,
        internalForwardingTyped, analysisMode, samplePopulation,
        sampledPopulation, scaledEstimate, planBindings, viewerReadOnly,
        viewerLocal, viewerClaimsOnlyEvidence, previewInference>>

ServeViewerCandidate ==
    /\ "Viewer" \notin produced
    /\ "Artifacts" \in (checked \cup rejected)
    /\ \E source \in {"MaterializedView", "GraphIR"},
          corruptCandidate \in BOOLEAN :
        /\ source \in checked
        /\ produced' = produced \cup {"Viewer"}
        /\ writer' = [writer EXCEPT !["Viewer"] = "L4"]
        /\ sourceStage' = [sourceStage EXCEPT !["Viewer"] = source]
        /\ sourceReceiptDigest' = [sourceReceiptDigest EXCEPT
            !["Viewer"] = receiptDigest[source]]
        /\ viewerReadOnly' = TRUE
        /\ viewerLocal' = ~corruptCandidate
        /\ viewerClaimsOnlyEvidence' = ~corruptCandidate
        /\ viewerIdentityExact' = ~corruptCandidate
    /\ lastAction' = "ServeViewerCandidate"
    /\ UNCHANGED <<receiptDigest, ingestContractVars, physicalContractVars, scopeContractVars,
        analysisContractVars, planContractVars, artifactContractVars,
        previewCapabilityValidated, releaseContractVars>>
    /\ UNCHANGED <<checked, rejected, receiptParent, identities,
        hierarchyRows, stageEdges, laneCapacity, facePairsA, facePairsB,
        laneRateNumerator, laneRateDenominator, matedConnectors,
        connectorMedium, connectorMediumSource, guidedHypotheses,
        reachabilityScope, domainOf, completePortDefs,
        internalForwardingTyped, analysisMode, samplePopulation,
        sampledPopulation, scaledEstimate, planBindings, artifactUsesPlan,
        artifactInputDigests, artifactByteDigest, pricingMode,
        previewInference>>

AssessReleaseCandidate ==
    /\ "Artifacts" \in checked
    /\ "Viewer" \in (checked \cup rejected)
    /\ "ReleaseEvidence" \notin produced
    /\ \E corruptCandidate \in BOOLEAN :
        /\ produced' = produced \cup {"ReleaseEvidence"}
        /\ writer' = [writer EXCEPT !["ReleaseEvidence"] = "L4"]
        /\ sourceStage' = [sourceStage EXCEPT !["ReleaseEvidence"] = "Artifacts"]
        /\ sourceReceiptDigest' = [sourceReceiptDigest EXCEPT
            !["ReleaseEvidence"] = receiptDigest["Artifacts"]]
        /\ scaleTopologySize' = Cardinality(Entities)
        /\ scaleHardwareBound' = TRUE
        /\ scaleMemoryMeasured' = IF corruptCandidate THEN 2 ELSE 1
        /\ scaleMemoryLimit' = 1
        /\ scaleBuildMeasured' = 1
        /\ scaleBuildLimit' = 1
        /\ scaleLoadMeasured' = 1
        /\ scaleLoadLimit' = 1
        /\ gateResults' = [field \in CanonicalGateFields |->
            IF corruptCandidate /\ field = "GateDesktopRuntime" THEN FALSE ELSE TRUE]
    /\ lastAction' = "AssessReleaseCandidate"
    /\ UNCHANGED <<checked, rejected, receiptParent, receiptDigest,
        identities, hierarchyRows, stageEdges, laneCapacity, facePairsA,
        facePairsB, laneRateNumerator, laneRateDenominator, matedConnectors,
        connectorMedium, connectorMediumSource, guidedHypotheses,
        reachabilityScope, domainOf, completePortDefs,
        internalForwardingTyped, analysisMode, samplePopulation,
        sampledPopulation, scaledEstimate, planBindings, artifactUsesPlan,
        artifactInputDigests, artifactByteDigest, pricingMode,
        viewerReadOnly, viewerLocal, viewerClaimsOnlyEvidence,
        previewInference>>
    /\ UNCHANGED <<ingestContractVars, physicalContractVars, scopeContractVars,
        analysisContractVars, planContractVars, artifactContractVars,
        viewerContractVars>>

ExactMediaAvailable ==
    \A entity \in matedConnectors :
        /\ connectorMedium[entity] # "Unknown"
        /\ connectorMediumSource[entity] \in {"Authored", "Observed", "Confirmed"}

UnmatedMediaAbsent ==
    \A entity \in (Entities \ matedConnectors) :
        /\ connectorMedium[entity] = "Unknown"
        /\ connectorMediumSource[entity] = "None"

\* Downstream stages must carry the same typed hierarchy facts; their row
\* storage order may differ without changing meaning.
SameHierarchy(stage, source) ==
    HierarchyFacts(hierarchyRows[stage]) = HierarchyFacts(hierarchyRows[source])

SourceChecked(stage) ==
    /\ sourceStage[stage] \in checked
    /\ sourceReceiptDigest[stage] = receiptDigest[sourceStage[stage]]

IntentCandidateValid ==
    /\ SourceChecked("Intent")
    /\ entryDocumentKind = "Yaml"
    /\ identities["Intent"] = Entities
    /\ stageEdges["Intent"] = AuthoritativeEdges
    /\ authoredHardConstraint \in SupportedConstraintInputs

ResolvedCandidateValid ==
    /\ SourceChecked("Resolved")
    /\ identities["Resolved"] = identities["Intent"]
    /\ stageEdges["Resolved"] = stageEdges["Intent"]
    /\ catalogDigest = "CatalogDigest"
    /\ laneCapacity \in CapacityChoices
    /\ facePairsA + facePairsB > 0
    /\ laneRateNumerator = laneCapacity
    /\ laneRateDenominator = facePairsA + facePairsB
    /\ reachabilityScope \in {"Global", "ExplicitDomains"}
    /\ reachabilityScope = ScopeForSource(declaredScopeSource)
    /\ domainOf = IF reachabilityScope = "Global"
                    THEN GlobalDomainMap ELSE ExplicitDomainMap

StructuralCandidateValid ==
    /\ SourceChecked("StructuralSpec")
    /\ identities["StructuralSpec"] = identities["Resolved"]
    /\ HierarchyIdentityComplete(hierarchyRows["StructuralSpec"])
    /\ SiblingOrderFacts(hierarchyRows["StructuralSpec"])
    /\ TraversalOrderFacts(hierarchyRows["StructuralSpec"])
    /\ stageEdges["StructuralSpec"] = stageEdges["Resolved"]

FabricCandidateValid ==
    /\ SourceChecked("FabricDef")
    /\ identities["FabricDef"] = identities["StructuralSpec"]
    /\ SameHierarchy("FabricDef", "StructuralSpec")
    /\ stageEdges["FabricDef"] = stageEdges["StructuralSpec"]
    /\ completePortDefs = CanonicalPortOwnership
    /\ physicalCables["FabricDef"] = CanonicalPhysicalCables
    /\ connectorPairs = CanonicalConnectorPairs
    /\ boundMaxHop = AuthoredMaxHop(authoredHardConstraint)

MaterializedCandidateValid ==
    /\ SourceChecked("MaterializedView")
    /\ identities["MaterializedView"] = identities["FabricDef"]
    /\ SameHierarchy("MaterializedView", "FabricDef")
    /\ stageEdges["MaterializedView"] = stageEdges["FabricDef"]
    /\ physicalCables["MaterializedView"] = physicalCables["FabricDef"]
    /\ ExactMediaAvailable
    /\ UnmatedMediaAbsent

GraphCandidateValid ==
    /\ SourceChecked("GraphIR")
    /\ identities["GraphIR"] = identities["FabricDef"]
    /\ SameHierarchy("GraphIR", "FabricDef")
    /\ stageEdges["GraphIR"] = stageEdges["FabricDef"]
    /\ physicalCables["GraphIR"] = physicalCables["FabricDef"]
    /\ completePortDefs = CanonicalPortOwnership
    /\ internalForwardingTyped = CanonicalInternalForwarding
    /\ reachabilityScope \in {"Global", "ExplicitDomains"}
    /\ ScopedReachability(physicalCables["GraphIR"])
    /\ graphPersistedEvidence = GraphPersistenceFields
    /\ graphPersistedScope = reachabilityScope
    /\ boundMaxHop > 0 => HopDiameter(physicalCables["GraphIR"]) <= boundMaxHop

AnalysisCandidateValid ==
    /\ SourceChecked("Analysis")
    /\ analysisMode \in {"Exact", "Approximate"}
    /\ samplePopulation = Cardinality(Entities)
    /\ sampledPopulation <= samplePopulation
    /\ ~scaledEstimate
    /\ analysisMode = "Exact" => sampledPopulation = samplePopulation
    /\ analysisMode = "Approximate" => sampledPopulation < samplePopulation
    /\ nMinusOneClaim = NMinusOneWithinDomains(physicalCables["GraphIR"])
    /\ simulationEvidence = SimulationEvidenceFields

PlanCandidateValid ==
    /\ SourceChecked("Plan")
    /\ planBindings = ExpectedPlanBindings
    /\ reconciliationPartitions = {"Adds", "Removes", "Changes", "Matches"}
    /\ workspaceEvidence = {"VersionedCodec", "ContentAddressed", "ParentReceipt"}
    /\ applyEffect \in {"DryRunArtifact", "PhysicalAdapter"}

ArtifactCandidateValid ==
    /\ SourceChecked("Artifacts")
    /\ artifactByteDigest = "ArtifactDigest"
    /\ artifactInputDigests = ExpectedArtifactInputs(artifactUsesPlan)
    /\ artifactUsesPlan => "Plan" \in checked
    /\ pricingMode \in {"Unpriced", "Exact"}
    /\ artifactEvidence = {"AtomicOutputSet", "SafePathEncoding",
        "ContainmentChecked", "ScheduleDeclared", "AllInputsBound"}
    /\ pricingMode = "Exact" =>
        /\ priceMinorUnits \in Nat
        /\ currencyExponent \in 0..3

ViewerCandidateValid ==
    /\ SourceChecked("Viewer")
    /\ viewerReadOnly
    /\ viewerLocal
    /\ viewerClaimsOnlyEvidence
    /\ viewerIdentityExact

ReleaseCandidateValid ==
    /\ SourceChecked("ReleaseEvidence")
    /\ scaleTopologySize = Cardinality(Entities)
    /\ scaleTopologySize > 0
    /\ scaleHardwareBound
    /\ scaleMemoryMeasured <= scaleMemoryLimit
    /\ scaleBuildMeasured <= scaleBuildLimit
    /\ scaleLoadMeasured <= scaleLoadLimit
    /\ \A field \in CanonicalGateFields : gateResults[field]

CandidateValid(stage) ==
    CASE stage = "Intent"           -> IntentCandidateValid
      [] stage = "Resolved"         -> ResolvedCandidateValid
      [] stage = "StructuralSpec"   -> StructuralCandidateValid
      [] stage = "FabricDef"        -> FabricCandidateValid
      [] stage = "MaterializedView" -> MaterializedCandidateValid
      [] stage = "GraphIR"          -> GraphCandidateValid
      [] stage = "Analysis"         -> AnalysisCandidateValid
      [] stage = "Plan"             -> PlanCandidateValid
      [] stage = "Artifacts"        -> ArtifactCandidateValid
      [] stage = "Viewer"           -> ViewerCandidateValid
      [] stage = "ReleaseEvidence"  -> ReleaseCandidateValid

ExpectedReceiptParent(stage) ==
    CASE stage = "Intent"           -> "Root"
      [] stage = "FabricDef"        -> "Intent"
      [] stage = "MaterializedView" -> "FabricDef"
      [] stage = "GraphIR"          -> "FabricDef"
      [] stage = "Plan"             -> "GraphIR"
      [] stage = "ReleaseEvidence"  -> "Artifacts"
      [] OTHER                       -> "None"

ValidateOne(stage) ==
    /\ stage \in DecisionStages
    /\ stage \in produced
    /\ stage \notin (checked \cup rejected)
    /\ CandidateValid(stage)
    /\ checked' = checked \cup {stage}
    /\ receiptParent' = [receiptParent EXCEPT
        ![stage] = ExpectedReceiptParent(stage)]
    /\ receiptDigest' = [receiptDigest EXCEPT
        ![stage] = ExpectedReceiptDigest(stage)]
    /\ lastAction' = "ValidateCandidate"
    /\ UNCHANGED <<sourceReceiptDigest, ingestContractVars,
        physicalContractVars, scopeContractVars, analysisContractVars, planContractVars,
        artifactContractVars, viewerContractVars, releaseContractVars>>
    /\ UNCHANGED <<produced, rejected, writer, sourceStage, identities,
        hierarchyRows, stageEdges, laneCapacity, facePairsA, facePairsB,
        laneRateNumerator, laneRateDenominator, matedConnectors,
        connectorMedium, connectorMediumSource, guidedHypotheses,
        reachabilityScope, domainOf, completePortDefs,
        internalForwardingTyped, analysisMode, samplePopulation,
        sampledPopulation, scaledEstimate, planBindings, artifactUsesPlan,
        artifactInputDigests, artifactByteDigest, pricingMode,
        viewerReadOnly, viewerLocal, viewerClaimsOnlyEvidence,
        previewInference>>

\* Non-release validation. TLC reports these transitions as ValidateOne.
ValidateCandidate ==
    \E stage \in DecisionStages \ {"ReleaseEvidence"} : ValidateOne(stage)

\* Successful release validation is a separately named action so the formal
\* gate can require its exact transition count (RT-ARCH-069). The leading
\* conjunct is implied by ReleaseEvidence having been produced (checked only
\* grows), so it changes neither enabledness nor the successor relation; it
\* only stops TLC from merging this arm into the ValidateOne coverage label.
ValidateReleaseEvidence ==
    /\ "Artifacts" \in checked
    /\ ValidateOne("ReleaseEvidence")

RejectOne(stage) ==
    /\ stage \in DecisionStages
    /\ stage \in produced
    /\ stage \notin (checked \cup rejected)
    /\ ~CandidateValid(stage)
    /\ rejected' = rejected \cup {stage}
    /\ lastAction' = "RejectCandidate"
    /\ UNCHANGED <<receiptBindingVars, ingestContractVars,
        physicalContractVars, scopeContractVars, analysisContractVars, planContractVars,
        artifactContractVars, viewerContractVars, releaseContractVars>>
    /\ UNCHANGED <<produced, checked, writer, sourceStage, receiptParent,
        identities, hierarchyRows, stageEdges, laneCapacity, facePairsA,
        facePairsB, laneRateNumerator, laneRateDenominator,
        matedConnectors, connectorMedium, connectorMediumSource,
        guidedHypotheses, reachabilityScope, domainOf, completePortDefs,
        internalForwardingTyped, analysisMode, samplePopulation,
        sampledPopulation, scaledEstimate, planBindings, artifactUsesPlan,
        artifactInputDigests, artifactByteDigest, pricingMode,
        viewerReadOnly, viewerLocal, viewerClaimsOnlyEvidence,
        previewInference>>

RejectCandidate == \E stage \in DecisionStages : RejectOne(stage)
DecideCandidate == ValidateCandidate \/ ValidateReleaseEvidence \/ RejectCandidate

Next ==
    \/ DecodeCandidate
    \/ ResolveCandidate
    \/ ResolvePortablePreview
    \/ ElaborateCandidate
    \/ ExpandCandidate
    \/ RecordExactMedium
    \/ RecordGuidedHypothesis
    \/ ConfirmHypothesis
    \/ MaterializeCandidate
    \/ LowerGraphCandidate
    \/ AnalyzeCandidate
    \/ ReconcileCandidate
    \/ EmitArtifactCandidate
    \/ ServeViewerCandidate
    \/ AssessReleaseCandidate
    \/ DecideCandidate

\* Fairness excludes an infinite Init stutter and requires every continuously
\* enabled pipeline/decision boundary to advance. Corrupt candidates may stop
\* their branch by rejection; faithful candidates continue to checked output.
Spec ==
    /\ Init
    /\ [][Next]_vars
    /\ WF_vars(DecodeCandidate)
    /\ WF_vars(DecideCandidate)
    /\ WF_vars(ResolveCandidate)
    /\ WF_vars(ResolvePortablePreview)
    /\ WF_vars(ElaborateCandidate)
    /\ WF_vars(ExpandCandidate)
    /\ WF_vars(MaterializeCandidate)
    /\ WF_vars(LowerGraphCandidate)
    /\ WF_vars(AnalyzeCandidate)
    /\ WF_vars(ReconcileCandidate)
    /\ WF_vars(EmitArtifactCandidate)
    /\ WF_vars(ServeViewerCandidate)
    /\ WF_vars(AssessReleaseCandidate)

\* -------------------------------------------------------------------------
\* Safety, refinement, and construction-oracle properties.

TypeOK ==
    /\ produced \subseteq Stages
    /\ checked \subseteq produced
    /\ rejected \subseteq produced
    /\ writer \in [Stages -> (Layers \cup {"None"})]
    /\ sourceStage \in [Stages -> StageOrNone]
    /\ receiptParent \in [Stages -> StageOrNone]
    /\ receiptDigest \in [Stages -> DigestTokens]
    /\ sourceReceiptDigest \in [Stages -> DigestTokens]
    /\ identities \in [Stages -> SUBSET Entities]
    /\ DOMAIN hierarchyRows = Stages
    /\ \A stage \in Stages :
        /\ DOMAIN hierarchyRows[stage] = 1..Len(hierarchyRows[stage])
        /\ \A i \in DOMAIN hierarchyRows[stage] :
            hierarchyRows[stage][i] \in HierarchyRowUniverse
    /\ stageEdges \in [Stages -> SUBSET (Entities \X Entities)]
    /\ physicalCables \in [Stages -> SUBSET PhysicalCableUniverse]
    /\ entryDocumentKind \in {"None", "Yaml", "StandaloneStar"}
    /\ catalogDigest \in DigestTokens
    /\ authoredHardConstraint \in AuthoredConstraintInputs
    /\ boundMaxHop \in {0, MaxHopBound}
    /\ laneCapacity \in CapacityChoices \cup {0}
    /\ facePairsA \in PairChoices
    /\ facePairsB \in PairChoices
    /\ laneRateNumerator \in Nat
    /\ laneRateDenominator \in Nat
    /\ matedConnectors \subseteq Entities
    /\ connectorMedium \in [Entities -> Mediums]
    /\ connectorMediumSource \in [Entities -> MediumSources]
    /\ guidedHypotheses \subseteq {"CableMedium"}
    /\ reachabilityScope \in Scopes
    /\ domainOf \in [Entities -> Entities]
    /\ declaredScopeSource \in ScopeSources
    /\ graphPersistedScope \in Scopes
    /\ graphPersistedEvidence \subseteq GraphPersistenceFields
    /\ completePortDefs \subseteq (Entities \X Entities)
    /\ connectorPairs \subseteq (Entities \X Entities)
    /\ internalForwardingTyped \subseteq (Entities \X Entities)
    /\ analysisMode \in AnalysisModes
    /\ samplePopulation \in Nat
    /\ sampledPopulation \in Nat
    /\ scaledEstimate \in BOOLEAN
    /\ nMinusOneClaim \in BOOLEAN
    /\ simulationEvidence \subseteq SimulationEvidenceFields
    /\ planBindings \in [PlanBindingFields -> DigestTokens]
    /\ reconciliationPartitions \subseteq {"Adds", "Removes", "Changes", "Matches"}
    /\ workspaceEvidence \subseteq {"VersionedCodec", "ContentAddressed", "ParentReceipt"}
    /\ applyEffect \in {"None", "DryRunArtifact", "PhysicalAdapter"}
    /\ artifactUsesPlan \in BOOLEAN
    /\ artifactInputDigests \subseteq (ArtifactInputFields \X DigestTokens)
    /\ artifactByteDigest \in DigestTokens
    /\ artifactEvidence \subseteq {"AtomicOutputSet", "SafePathEncoding",
        "ContainmentChecked", "ScheduleDeclared", "AllInputsBound"}
    /\ pricingMode \in PricingModes
    /\ priceMinorUnits \in Nat
    /\ currencyExponent \in 0..3
    /\ viewerReadOnly \in BOOLEAN
    /\ viewerLocal \in BOOLEAN
    /\ viewerClaimsOnlyEvidence \in BOOLEAN
    /\ viewerIdentityExact \in BOOLEAN
    /\ previewCapabilityValidated \in BOOLEAN
    /\ scaleTopologySize \in Nat
    /\ scaleHardwareBound \in BOOLEAN
    /\ scaleMemoryMeasured \in Nat
    /\ scaleMemoryLimit \in Nat
    /\ scaleBuildMeasured \in Nat
    /\ scaleBuildLimit \in Nat
    /\ scaleLoadMeasured \in Nat
    /\ scaleLoadLimit \in Nat
    /\ gateResults \in [CanonicalGateFields -> BOOLEAN]
    /\ previewInference \subseteq {"ArithmeticSizing", "PresentationLayout"}
    /\ lastAction \in Actions

CandidateValidationSeparation ==
    /\ checked \cap rejected = {}
    /\ \A stage \in (checked \cap DecisionStages) : CandidateValid(stage)
    /\ \A stage \in rejected : stage \notin checked

NoStageSkipping ==
    \A stage \in (checked \ {"Bytes"}) :
        /\ sourceStage[stage] \in checked
        /\ sourceReceiptDigest[stage] = receiptDigest[sourceStage[stage]]

LayerOwnership ==
    \A stage \in produced : writer[stage] = StageWriter[stage]

TrustChainIsClosed ==
    /\ "Intent" \in checked => receiptParent["Intent"] = "Root"
    /\ "FabricDef" \in checked => receiptParent["FabricDef"] = "Intent"
    /\ "MaterializedView" \in checked =>
        receiptParent["MaterializedView"] = "FabricDef"
    /\ "GraphIR" \in checked => receiptParent["GraphIR"] = "FabricDef"
    /\ "Plan" \in checked =>
        /\ receiptParent["Plan"] = "GraphIR"
        /\ planBindings = ExpectedPlanBindings
    /\ "ReleaseEvidence" \in checked =>
        /\ receiptParent["ReleaseEvidence"] = "Artifacts"
        /\ sourceReceiptDigest["ReleaseEvidence"] = receiptDigest["Artifacts"]

\* Shared identity/hierarchy carriage: complete identity, parent, kind and
\* owner relations, and the same typed facts at every downstream stage.
IdentityAndHierarchyPreserved ==
    /\ "StructuralSpec" \in checked =>
        /\ identities["StructuralSpec"] = identities["Resolved"]
        /\ HierarchyIdentityComplete(hierarchyRows["StructuralSpec"])
    /\ "FabricDef" \in checked =>
        /\ identities["FabricDef"] = identities["StructuralSpec"]
        /\ SameHierarchy("FabricDef", "StructuralSpec")
    /\ "MaterializedView" \in checked =>
        /\ identities["MaterializedView"] = identities["FabricDef"]
        /\ SameHierarchy("MaterializedView", "FabricDef")
    /\ "GraphIR" \in checked =>
        /\ identities["GraphIR"] = identities["FabricDef"]
        /\ SameHierarchy("GraphIR", "FabricDef")

\* RT-PRD-HIER-001 (RT-ARCH-071): sibling order is an authoritative typed
\* fact at every checked hierarchy stage, independently of traversal order.
HierarchySiblingOrderIsAuthoritative ==
    \A stage \in (HierarchyStages \cap checked) :
        SiblingOrderFacts(hierarchyRows[stage])

\* RT-PRD-HIER-001 (RT-ARCH-071): traversal order equals the canonical
\* parent/sibling preorder at every checked hierarchy stage.
HierarchyTraversalOrderIsAuthoritative ==
    \A stage \in (HierarchyStages \cap checked) :
        TraversalOrderFacts(hierarchyRows[stage])

LaneRateDerivedFromAllPairs ==
    "Resolved" \in checked =>
        /\ laneRateDenominator = facePairsA + facePairsB
        /\ laneRateDenominator > 0
        /\ laneRateNumerator = laneCapacity

EightHundredGTwoMpo8IsOneHundredPerPair ==
    "Resolved" \in checked /\ laneCapacity = 800
        /\ facePairsA = 4 /\ facePairsB = 4
    => laneRateNumerator = 100 * laneRateDenominator

ConnectorMediumIsEvidenceBound ==
    /\ UnmatedMediaAbsent
    /\ "MaterializedView" \in checked => ExactMediaAvailable
    /\ \A entity \in Entities :
        connectorMediumSource[entity] = "Hypothesis"
        => "CableMedium" \in guidedHypotheses

CoreNeverConsumesPreviewInference ==
    /\ sourceStage["Resolved"] # "PortablePreview"
    /\ sourceStage["StructuralSpec"] # "PortablePreview"
    /\ sourceStage["FabricDef"] # "PortablePreview"
    /\ "PortablePreview" \notin checked

GraphIsFaithfulAndScoped ==
    "GraphIR" \in checked =>
        /\ stageEdges["GraphIR"] = stageEdges["FabricDef"]
        /\ physicalCables["GraphIR"] = physicalCables["FabricDef"]
        /\ completePortDefs = CanonicalPortOwnership
        /\ internalForwardingTyped = CanonicalInternalForwarding
        /\ reachabilityScope \in {"Global", "ExplicitDomains"}
        /\ DOMAIN domainOf = Entities
        /\ ScopedReachability(physicalCables["GraphIR"])

AnalysisClaimsAreHonest ==
    "Analysis" \in checked => AnalysisCandidateValid

OperationalOutputsAreValidatedAndBound ==
    /\ "Plan" \in checked => PlanCandidateValid
    /\ "Artifacts" \in checked => ArtifactCandidateValid
    /\ "Viewer" \in checked => ViewerCandidateValid

CoreBoundaryIsLocal ==
    "Viewer" \in checked =>
        /\ viewerReadOnly
        /\ viewerLocal

\* Requirement-specific refinement obligations. These operators bind catalog
\* requirements to concrete state predicates instead of routing them through a
\* generic completeness/cardinality assertion. More detailed algorithm models
\* and mapped implementation tests refine each predicate.
\* RT-PRD-CONSTR-001 (RT-ARCH-039): the authored max-hop bound is bound into
\* the checked FabricDef unchanged and is discharged by the checked GraphIR.
AuthoredConstraintsAreDischarged ==
    /\ "FabricDef" \in checked =>
        boundMaxHop = AuthoredMaxHop(authoredHardConstraint)
    /\ "GraphIR" \in checked /\ authoredHardConstraint = "MaxHop" =>
        HopDiameter(physicalCables["GraphIR"]) <= MaxHopBound

\* RT-PRD-CONSTR-001 (RT-ARCH-039): a zero bound or an unsupported
\* hard-looking field never becomes a checked intent.
UnsupportedHardConstraintsAreRejected ==
    "Intent" \in checked => authoredHardConstraint \in SupportedConstraintInputs

WorkspaceCodecAndAncestryAreBound ==
    "Plan" \in checked =>
        /\ workspaceEvidence = {"VersionedCodec", "ContentAddressed", "ParentReceipt"}
        /\ sourceReceiptDigest["Plan"] = receiptDigest["GraphIR"]

ApplyEffectIsExplicit ==
    "Plan" \in checked =>
        /\ applyEffect \in {"DryRunArtifact", "PhysicalAdapter"}
        /\ planBindings["Approval"] = "ApprovalDigest"

ArtifactPathsAreEvidenceBound ==
    "Artifacts" \in checked =>
        /\ "SafePathEncoding" \in artifactEvidence
        /\ "ContainmentChecked" \in artifactEvidence
        /\ artifactByteDigest = "ArtifactDigest"

SimulationClaimsAreDeterministic ==
    "Analysis" \in checked =>
        /\ sourceStage["Analysis"] = "GraphIR"
        /\ ~scaledEstimate
        /\ simulationEvidence = SimulationEvidenceFields

ScaleAcceptanceIsExecutable ==
    "ReleaseEvidence" \in checked =>
        /\ scaleTopologySize > 0
        /\ scaleHardwareBound
        /\ scaleMemoryMeasured <= scaleMemoryLimit
        /\ scaleBuildMeasured <= scaleBuildLimit
        /\ scaleLoadMeasured <= scaleLoadLimit

CanonicalGateCoversShippedSurfaces ==
    "ReleaseEvidence" \in checked =>
        \A field \in CanonicalGateFields :
            gateResults[field]

StrictCodecIsEnforced ==
    "Intent" \in checked =>
        /\ entryDocumentKind = "Yaml"
        /\ identities["Intent"] = Entities

CatalogDigestIsBound ==
    "Resolved" \in checked => catalogDigest = "CatalogDigest"

MatePairingIsBijective ==
    "FabricDef" \in checked => connectorPairs = CanonicalConnectorPairs

FabricRootSemanticsChecked ==
    "FabricDef" \in checked =>
        /\ completePortDefs = CanonicalPortOwnership
        /\ connectorPairs = CanonicalConnectorPairs
        /\ physicalCables["FabricDef"] = CanonicalPhysicalCables
        /\ AuthoredConstraintsAreDischarged

MaterializedRefinementIsLossless ==
    "MaterializedView" \in checked =>
        /\ identities["MaterializedView"] = identities["FabricDef"]
        /\ physicalCables["MaterializedView"] = physicalCables["FabricDef"]
        /\ ExactMediaAvailable

FailureIdentityIsPhysical ==
    "GraphIR" \in checked =>
        /\ physicalCables["GraphIR"] = CanonicalPhysicalCables
        /\ internalForwardingTyped = CanonicalInternalForwarding

ReconciliationPartitionIsComplete ==
    "Plan" \in checked =>
        reconciliationPartitions = {"Adds", "Removes", "Changes", "Matches"}

PlanInputsAreValueBound ==
    "Plan" \in checked => planBindings = ExpectedPlanBindings

ArtifactBytesAndInputsAreValueBound ==
    "Artifacts" \in checked =>
        /\ artifactByteDigest = "ArtifactDigest"
        /\ artifactInputDigests = ExpectedArtifactInputs(artifactUsesPlan)
        /\ "AtomicOutputSet" \in artifactEvidence

PricingUsesMinorUnits ==
    "Artifacts" \in checked /\ pricingMode = "Exact" =>
        /\ priceMinorUnits \in Nat
        /\ currencyExponent \in 0..3

ViewerIdentityIsExact ==
    "Viewer" \in checked => viewerIdentityExact

PreviewCapabilityIsValidated ==
    "PortablePreview" \in produced => previewCapabilityValidated

InternalForwardingIsTyped ==
    "GraphIR" \in checked =>
        internalForwardingTyped = CanonicalInternalForwarding

ScheduleContractIsDeclared ==
    "Artifacts" \in checked => "ScheduleDeclared" \in artifactEvidence

ExplicitPortsAreRequired ==
    "GraphIR" \in checked => completePortDefs = CanonicalPortOwnership

RejectedStagesDoNotPublish ==
    /\ checked \cap rejected = {}
    /\ "MaterializedView" \notin checked => "Artifacts" \notin checked
    /\ "GraphIR" \notin checked =>
        /\ "Analysis" \notin checked
        /\ "Plan" \notin checked
    /\ "Artifacts" \notin checked => "ReleaseEvidence" \notin checked

\* -------------------------------------------------------------------------
\* Requirement-specific predicates (RT-ARCH-070). Each requirement maps to at
\* least one predicate that no other requirement maps; shared cross-cutting
\* properties may only supplement it.

\* RT-PRD-BOUND-001: each produced stage read only a declared predecessor.
DeclaredSources(stage) ==
    CASE stage = "Intent"           -> {"Bytes"}
      [] stage = "Resolved"         -> {"Intent"}
      [] stage = "PortablePreview"  -> {"Intent"}
      [] stage = "StructuralSpec"   -> {"Resolved"}
      [] stage = "FabricDef"        -> {"StructuralSpec"}
      [] stage = "MaterializedView" -> {"FabricDef"}
      [] stage = "GraphIR"          -> {"FabricDef"}
      [] stage = "Analysis"         -> {"GraphIR"}
      [] stage = "Plan"             -> {"GraphIR"}
      [] stage = "Artifacts"        -> {"MaterializedView"}
      [] stage = "Viewer"           -> {"MaterializedView", "GraphIR"}
      [] stage = "ReleaseEvidence"  -> {"Artifacts"}
      [] OTHER                       -> {}
CoreReadsOnlyDeclaredPredecessors ==
    \A stage \in (produced \ {"Bytes"}) : sourceStage[stage] \in DeclaredSources(stage)

\* RT-PRD-CODEC-001: a rejected decode stops before any expansion stage.
MalformedDocumentsStopBeforeExpansion ==
    "Intent" \in rejected =>
        {"Resolved", "StructuralSpec", "FabricDef"} \cap produced = {}

\* RT-PRD-ENTRY-001: a standalone support script never starts a release.
StandaloneScriptNeverStartsRelease ==
    "ReleaseEvidence" \in produced => entryDocumentKind = "Yaml"

\* RT-PRD-EXP-001: the resolved witness has one native source boundary.
ResolvedWitnessIsNative ==
    "Resolved" \in produced =>
        /\ writer["Resolved"] = "L1"
        /\ sourceStage["Resolved"] = "Intent"
        /\ "Intent" \in checked

\* RT-PRD-EXP-002: preview output never feeds a checked stage.
PreviewNeverFeedsCheckedStages ==
    /\ \A stage \in Stages : sourceStage[stage] = "PortablePreview" => stage \notin checked
    /\ "PortablePreview" \in produced =>
        previewInference = {"ArithmeticSizing", "PresentationLayout"}

\* RT-PRD-EXP-003: expansion keeps port ownership unique and pairs owned.
ExpansionPreservesPortUniqueness ==
    "FabricDef" \in checked =>
        /\ \A port \in completePortDefs, other \in completePortDefs :
              port[1] = other[1] => port = other
        /\ \A pair \in connectorPairs :
              {pair[1], pair[2]} \subseteq identities["FabricDef"]

\* RT-PRD-PHYS-001: mated materialized endpoints agree on exact media.
MatedMediaAgree ==
    "MaterializedView" \in checked =>
        \A left \in matedConnectors, right \in matedConnectors :
            connectorMedium[left] = connectorMedium[right]

\* RT-PRD-GRAPH-001 / RT-ARCH-002: GraphIR persists typed evidence and the
\* exact declared scope contract, never a scope inferred from components.
GraphPersistenceIsTypedAndScoped ==
    "GraphIR" \in checked =>
        /\ graphPersistedEvidence = GraphPersistenceFields
        /\ graphPersistedScope = reachabilityScope

\* RT-PRD-GRAPH-001 / RT-ARCH-002: omitted domains denote an explicit Global
\* obligation; declared domains denote exactly ExplicitDomains.
ScopeContractMatchesDeclaredSource ==
    "Resolved" \in checked =>
        /\ declaredScopeSource \in {"DeclaredDomains", "OmittedDomains"}
        /\ reachabilityScope = ScopeForSource(declaredScopeSource)

\* RT-PRD-GRAPH-002: each design cable lowers to exactly its own relations.
GraphCablesBijectWithFabricCables ==
    "GraphIR" \in checked =>
        \A cable \in CableIds :
            {row \in physicalCables["GraphIR"] : row[1] = cable}
                = {row \in physicalCables["FabricDef"] : row[1] = cable}

\* RT-PRD-ANALYSIS-001: N-1 claims and sampling are stated per declared domain.
AnalysisUsesDeclaredScope ==
    "Analysis" \in checked =>
        /\ nMinusOneClaim = NMinusOneWithinDomains(physicalCables["GraphIR"])
        /\ analysisMode = "Approximate" => sampledPopulation < samplePopulation
        /\ analysisMode = "Exact" => sampledPopulation = samplePopulation

\* RT-PRD-INGEST-001: guided media, even once confirmed, retain provenance.
GuidedMediaRetainProvenance ==
    \A entity \in Entities :
        connectorMediumSource[entity] \in {"Hypothesis", "Confirmed"}
        => "CableMedium" \in guidedHypotheses

\* RT-PRD-OBS-001: an observed or authored medium is a concrete value.
ObservedEvidenceIsConcrete ==
    \A entity \in Entities :
        connectorMediumSource[entity] \in {"Authored", "Observed"}
        => /\ entity \in matedConnectors
           /\ connectorMedium[entity] # "Unknown"

\* RT-PRD-ART-001: artifacts consume only validated physical/plan input.
ArtifactsRequireValidatedInput ==
    "Artifacts" \in checked =>
        /\ sourceStage["Artifacts"] = "MaterializedView"
        /\ "MaterializedView" \in checked
        /\ artifactUsesPlan => "Plan" \in checked

\* RT-PRD-ART-002: the receipt chains every required external input digest.
ArtifactReceiptChainsEveryInput ==
    "Artifacts" \in checked =>
        /\ {entry[1] : entry \in artifactInputDigests} = RequiredArtifactFields(artifactUsesPlan)
        /\ \A entry \in artifactInputDigests : entry[2] \notin {"None", "StaleDigest"}

\* RT-PRD-PORT-001: every graph vertex identity has an explicit PortDef.
EveryGraphVertexHasExplicitPortDef ==
    "GraphIR" \in checked =>
        {port[1] : port \in completePortDefs} = identities["GraphIR"]

\* BEGIN GENERATED REQUIREMENT REGISTRY: derived from requirements.json by
\* generate_requirements.py. Do not edit by hand; regenerate instead.
RequirementIds == {
    "RT-PRD-BOUND-001",
    "RT-PRD-CODEC-001",
    "RT-PRD-ENTRY-001",
    "RT-PRD-REF-001",
    "RT-PRD-EXP-001",
    "RT-PRD-EXP-002",
    "RT-PRD-EXP-003",
    "RT-PRD-HIER-001",
    "RT-PRD-PAIR-001",
    "RT-PRD-OPTIC-001",
    "RT-PRD-PHYS-001",
    "RT-PRD-CONSTR-001",
    "RT-PRD-GRAPH-001",
    "RT-PRD-GRAPH-002",
    "RT-PRD-TRUST-001",
    "RT-PRD-TRUST-002",
    "RT-PRD-ANALYSIS-001",
    "RT-PRD-FAIL-001",
    "RT-PRD-INGEST-001",
    "RT-PRD-OBS-001",
    "RT-PRD-RECON-001",
    "RT-PRD-WS-001",
    "RT-PRD-APPLY-001",
    "RT-PRD-PLAN-001",
    "RT-PRD-ART-001",
    "RT-PRD-ART-002",
    "RT-PRD-PRICE-001",
    "RT-PRD-VIEW-001",
    "RT-PRD-WEB-001",
    "RT-PRD-FORWARD-001",
    "RT-PRD-SCHEDULE-001",
    "RT-PRD-SAFEIO-001",
    "RT-PRD-PORT-001",
    "RT-PRD-SIM-001",
    "RT-PRD-SCALE-001",
    "RT-PRD-TEST-001"
}

\* Advertised requirement-to-property relation (string-valued).
RequirementInvariantMap == [id \in RequirementIds |->
    CASE id = "RT-PRD-BOUND-001" -> {"CoreReadsOnlyDeclaredPredecessors", "CoreBoundaryIsLocal", "LayerOwnership"}
      [] id = "RT-PRD-CODEC-001" -> {"MalformedDocumentsStopBeforeExpansion", "StrictCodecIsEnforced", "RejectedStagesDoNotPublish"}
      [] id = "RT-PRD-ENTRY-001" -> {"StandaloneScriptNeverStartsRelease", "StrictCodecIsEnforced"}
      [] id = "RT-PRD-REF-001" -> {"CatalogDigestIsBound"}
      [] id = "RT-PRD-EXP-001" -> {"ResolvedWitnessIsNative", "NoStageSkipping", "CoreNeverConsumesPreviewInference"}
      [] id = "RT-PRD-EXP-002" -> {"PreviewNeverFeedsCheckedStages", "CoreNeverConsumesPreviewInference", "LayerOwnership"}
      [] id = "RT-PRD-EXP-003" -> {"ExpansionPreservesPortUniqueness", "NoStageSkipping", "IdentityAndHierarchyPreserved"}
      [] id = "RT-PRD-HIER-001" -> {"HierarchySiblingOrderIsAuthoritative", "HierarchyTraversalOrderIsAuthoritative", "IdentityAndHierarchyPreserved"}
      [] id = "RT-PRD-PAIR-001" -> {"MatePairingIsBijective", "RejectedStagesDoNotPublish"}
      [] id = "RT-PRD-OPTIC-001" -> {"LaneRateDerivedFromAllPairs", "EightHundredGTwoMpo8IsOneHundredPerPair"}
      [] id = "RT-PRD-PHYS-001" -> {"MatedMediaAgree", "ConnectorMediumIsEvidenceBound", "RejectedStagesDoNotPublish"}
      [] id = "RT-PRD-CONSTR-001" -> {"AuthoredConstraintsAreDischarged", "UnsupportedHardConstraintsAreRejected", "RejectedStagesDoNotPublish"}
      [] id = "RT-PRD-GRAPH-001" -> {"GraphPersistenceIsTypedAndScoped", "ScopeContractMatchesDeclaredSource", "GraphIsFaithfulAndScoped"}
      [] id = "RT-PRD-GRAPH-002" -> {"GraphCablesBijectWithFabricCables", "GraphIsFaithfulAndScoped", "ExplicitPortsAreRequired"}
      [] id = "RT-PRD-TRUST-001" -> {"FabricRootSemanticsChecked", "RejectedStagesDoNotPublish"}
      [] id = "RT-PRD-TRUST-002" -> {"MaterializedRefinementIsLossless", "TrustChainIsClosed"}
      [] id = "RT-PRD-ANALYSIS-001" -> {"AnalysisUsesDeclaredScope", "AnalysisClaimsAreHonest", "GraphIsFaithfulAndScoped"}
      [] id = "RT-PRD-FAIL-001" -> {"FailureIdentityIsPhysical", "RejectedStagesDoNotPublish"}
      [] id = "RT-PRD-INGEST-001" -> {"GuidedMediaRetainProvenance", "ConnectorMediumIsEvidenceBound", "CoreNeverConsumesPreviewInference"}
      [] id = "RT-PRD-OBS-001" -> {"ObservedEvidenceIsConcrete", "IdentityAndHierarchyPreserved", "ConnectorMediumIsEvidenceBound"}
      [] id = "RT-PRD-RECON-001" -> {"ReconciliationPartitionIsComplete", "TrustChainIsClosed"}
      [] id = "RT-PRD-WS-001" -> {"WorkspaceCodecAndAncestryAreBound", "RejectedStagesDoNotPublish"}
      [] id = "RT-PRD-APPLY-001" -> {"ApplyEffectIsExplicit"}
      [] id = "RT-PRD-PLAN-001" -> {"PlanInputsAreValueBound", "TrustChainIsClosed"}
      [] id = "RT-PRD-ART-001" -> {"ArtifactsRequireValidatedInput", "ArtifactBytesAndInputsAreValueBound", "RejectedStagesDoNotPublish"}
      [] id = "RT-PRD-ART-002" -> {"ArtifactReceiptChainsEveryInput", "ArtifactBytesAndInputsAreValueBound", "TrustChainIsClosed"}
      [] id = "RT-PRD-PRICE-001" -> {"PricingUsesMinorUnits"}
      [] id = "RT-PRD-VIEW-001" -> {"ViewerIdentityIsExact", "CoreBoundaryIsLocal"}
      [] id = "RT-PRD-WEB-001" -> {"PreviewCapabilityIsValidated", "CoreNeverConsumesPreviewInference"}
      [] id = "RT-PRD-FORWARD-001" -> {"InternalForwardingIsTyped"}
      [] id = "RT-PRD-SCHEDULE-001" -> {"ScheduleContractIsDeclared", "ConnectorMediumIsEvidenceBound"}
      [] id = "RT-PRD-SAFEIO-001" -> {"ArtifactPathsAreEvidenceBound", "RejectedStagesDoNotPublish"}
      [] id = "RT-PRD-PORT-001" -> {"EveryGraphVertexHasExplicitPortDef", "ExplicitPortsAreRequired", "RejectedStagesDoNotPublish"}
      [] id = "RT-PRD-SIM-001" -> {"SimulationClaimsAreDeterministic", "AnalysisClaimsAreHonest"}
      [] id = "RT-PRD-SCALE-001" -> {"ScaleAcceptanceIsExecutable"}
      [] id = "RT-PRD-TEST-001" -> {"CanonicalGateCoversShippedSurfaces"}]

\* Executable obligation: exactly the conjunction advertised above.
RequirementObligation(id) ==
    CASE id = "RT-PRD-BOUND-001" -> CoreReadsOnlyDeclaredPredecessors /\ CoreBoundaryIsLocal /\ LayerOwnership
      [] id = "RT-PRD-CODEC-001" -> MalformedDocumentsStopBeforeExpansion /\ StrictCodecIsEnforced /\ RejectedStagesDoNotPublish
      [] id = "RT-PRD-ENTRY-001" -> StandaloneScriptNeverStartsRelease /\ StrictCodecIsEnforced
      [] id = "RT-PRD-REF-001" -> CatalogDigestIsBound
      [] id = "RT-PRD-EXP-001" -> ResolvedWitnessIsNative /\ NoStageSkipping /\ CoreNeverConsumesPreviewInference
      [] id = "RT-PRD-EXP-002" -> PreviewNeverFeedsCheckedStages /\ CoreNeverConsumesPreviewInference /\ LayerOwnership
      [] id = "RT-PRD-EXP-003" -> ExpansionPreservesPortUniqueness /\ NoStageSkipping /\ IdentityAndHierarchyPreserved
      [] id = "RT-PRD-HIER-001" -> HierarchySiblingOrderIsAuthoritative /\ HierarchyTraversalOrderIsAuthoritative /\ IdentityAndHierarchyPreserved
      [] id = "RT-PRD-PAIR-001" -> MatePairingIsBijective /\ RejectedStagesDoNotPublish
      [] id = "RT-PRD-OPTIC-001" -> LaneRateDerivedFromAllPairs /\ EightHundredGTwoMpo8IsOneHundredPerPair
      [] id = "RT-PRD-PHYS-001" -> MatedMediaAgree /\ ConnectorMediumIsEvidenceBound /\ RejectedStagesDoNotPublish
      [] id = "RT-PRD-CONSTR-001" -> AuthoredConstraintsAreDischarged /\ UnsupportedHardConstraintsAreRejected /\ RejectedStagesDoNotPublish
      [] id = "RT-PRD-GRAPH-001" -> GraphPersistenceIsTypedAndScoped /\ ScopeContractMatchesDeclaredSource /\ GraphIsFaithfulAndScoped
      [] id = "RT-PRD-GRAPH-002" -> GraphCablesBijectWithFabricCables /\ GraphIsFaithfulAndScoped /\ ExplicitPortsAreRequired
      [] id = "RT-PRD-TRUST-001" -> FabricRootSemanticsChecked /\ RejectedStagesDoNotPublish
      [] id = "RT-PRD-TRUST-002" -> MaterializedRefinementIsLossless /\ TrustChainIsClosed
      [] id = "RT-PRD-ANALYSIS-001" -> AnalysisUsesDeclaredScope /\ AnalysisClaimsAreHonest /\ GraphIsFaithfulAndScoped
      [] id = "RT-PRD-FAIL-001" -> FailureIdentityIsPhysical /\ RejectedStagesDoNotPublish
      [] id = "RT-PRD-INGEST-001" -> GuidedMediaRetainProvenance /\ ConnectorMediumIsEvidenceBound /\ CoreNeverConsumesPreviewInference
      [] id = "RT-PRD-OBS-001" -> ObservedEvidenceIsConcrete /\ IdentityAndHierarchyPreserved /\ ConnectorMediumIsEvidenceBound
      [] id = "RT-PRD-RECON-001" -> ReconciliationPartitionIsComplete /\ TrustChainIsClosed
      [] id = "RT-PRD-WS-001" -> WorkspaceCodecAndAncestryAreBound /\ RejectedStagesDoNotPublish
      [] id = "RT-PRD-APPLY-001" -> ApplyEffectIsExplicit
      [] id = "RT-PRD-PLAN-001" -> PlanInputsAreValueBound /\ TrustChainIsClosed
      [] id = "RT-PRD-ART-001" -> ArtifactsRequireValidatedInput /\ ArtifactBytesAndInputsAreValueBound /\ RejectedStagesDoNotPublish
      [] id = "RT-PRD-ART-002" -> ArtifactReceiptChainsEveryInput /\ ArtifactBytesAndInputsAreValueBound /\ TrustChainIsClosed
      [] id = "RT-PRD-PRICE-001" -> PricingUsesMinorUnits
      [] id = "RT-PRD-VIEW-001" -> ViewerIdentityIsExact /\ CoreBoundaryIsLocal
      [] id = "RT-PRD-WEB-001" -> PreviewCapabilityIsValidated /\ CoreNeverConsumesPreviewInference
      [] id = "RT-PRD-FORWARD-001" -> InternalForwardingIsTyped
      [] id = "RT-PRD-SCHEDULE-001" -> ScheduleContractIsDeclared /\ ConnectorMediumIsEvidenceBound
      [] id = "RT-PRD-SAFEIO-001" -> ArtifactPathsAreEvidenceBound /\ RejectedStagesDoNotPublish
      [] id = "RT-PRD-PORT-001" -> EveryGraphVertexHasExplicitPortDef /\ ExplicitPortsAreRequired /\ RejectedStagesDoNotPublish
      [] id = "RT-PRD-SIM-001" -> SimulationClaimsAreDeterministic /\ AnalysisClaimsAreHonest
      [] id = "RT-PRD-SCALE-001" -> ScaleAcceptanceIsExecutable
      [] id = "RT-PRD-TEST-001" -> CanonicalGateCoversShippedSurfaces
\* END GENERATED REQUIREMENT REGISTRY

\* This property is state-dependent (not a constant-level assertion): every
\* published stage has an owner and concrete source edge, every checked
\* decision stage satisfies its requirement-specific predicate, and the
\* machine-readable catalog separately proves all RequirementIds are mapped.
ConstructibleOracle ==
    /\ produced \subseteq DOMAIN StageWriter
    /\ \A stage \in (produced \ {"Bytes"}) : sourceStage[stage] # "None"
    /\ \A stage \in (checked \cap DecisionStages) : CandidateValid(stage)
    /\ DOMAIN RequirementInvariantMap = RequirementIds
    /\ \A id \in RequirementIds : RequirementObligation(id)

CandidateEventuallyDecided ==
    [](
        \A stage \in DecisionStages :
            stage \in produced => <>(stage \in checked \/ stage \in rejected)
    )

PipelineEventuallyCompletesOrRejects ==
    <>(
        \/ "ReleaseEvidence" \in checked
        \/ rejected # {}
    )

\* Coverage witness: the success gate expects a counterexample to this
\* predicate, proving that checked release output is actually reachable.
NoSuccessfulReleaseYet == "ReleaseEvidence" \notin checked

\* Existential witness predicates (checked by check_prd_witnesses.py; never
\* configured as ordinary safety invariants). Each must be violated.
NoReversedStorageChecked ==
    ~("StructuralSpec" \in checked
      /\ hierarchyRows["StructuralSpec"][1].node # "HRack")
NoCheckedGraphForOmittedDomains ==
    ~("GraphIR" \in checked /\ declaredScopeSource = "OmittedDomains")
NoCheckedGraphForDeclaredDomains ==
    ~("GraphIR" \in checked /\ declaredScopeSource = "DeclaredDomains")
NoCheckedMaxHopDischarge ==
    ~("GraphIR" \in checked /\ authoredHardConstraint = "MaxHop")
NoUnsupportedConstraintRejection ==
    ~("Intent" \in rejected /\ authoredHardConstraint = "UnsupportedField"
      /\ entryDocumentKind = "Yaml" /\ identities["Intent"] = Entities)
NoSiblingOnlySwapRejected ==
    ~("StructuralSpec" \in rejected
      /\ HierarchyIdentityComplete(hierarchyRows["StructuralSpec"])
      /\ ~SiblingOrderFacts(hierarchyRows["StructuralSpec"])
      /\ TraversalOrderFacts(hierarchyRows["StructuralSpec"]))
NoTraversalOnlySwapRejected ==
    ~("StructuralSpec" \in rejected
      /\ HierarchyIdentityComplete(hierarchyRows["StructuralSpec"])
      /\ SiblingOrderFacts(hierarchyRows["StructuralSpec"])
      /\ ~TraversalOrderFacts(hierarchyRows["StructuralSpec"]))
NoObservedComponentScopeRejected ==
    ~("Resolved" \in rejected /\ declaredScopeSource = "OmittedDomains"
      /\ reachabilityScope = "ExplicitDomains"
      /\ laneRateDenominator = facePairsA + facePairsB)

=============================================================================
