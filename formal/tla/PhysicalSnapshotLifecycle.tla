--------------------- MODULE PhysicalSnapshotLifecycle ---------------------
\* Bounded formal model of the `computwin.physical-snapshot.v1` sealed archive
\* publication, offline admission, and replay verification protocol
\* (`crates/fabric-engine/src/model_store/physical.rs` and
\* `crates/fabric-engine/src/model_store.rs`).
\*
\* State covers:
\*   - Normalized `model.sqlite` tables: `physical_term`, `authored_clause`,
\*     `physical_port`, `domain_decls`, `assessment` (scoped evaluation capture
\*     plus resolution/rack/stock/port candidate verdicts), and `validation`
\*     (persisted engineering findings).
\*   - `seal` (`model_format`, `sha256`, `model_id`).
\*   - `authority` (`"DiagnosticOnly"` vs `"Checked"` native certificate) and
\*     the certificate's bound model digest `certBoundModelId`.
\*   - `sourcePresence` (`"OnlineWithSources"` vs `"OfflineSourceFree"`).
\*   - Adversary tamper actions (`MutateBytesWithoutReseal`,
\*     `ResealForgedFinding`, `ResealMutatedPortBinding`,
\*     `ResealMutatedAuthoredClause`, `ResealForgedDerivedScope`,
\*     `ResealForgedInfeasibleCandidate`, `OmitModelFormat`).
\*   - Verification pipeline transitions:
\*     `OpenSealed` -> `ReadNormalized` -> `VerifyProofDeclarations`
\*     -> `VerifyInstallationClauses` -> `VerifyRackAndStockSearch`
\*     -> `ReplayAuthoredClauses` -> `RederiveEngineeringFindings`
\*     -> `AdmitCheckedCertificate`.
EXTENDS Naturals, FiniteSets, Sequences

CONSTANT MaxTamperSteps
ASSUME MaxTamperSteps \in Nat /\ MaxTamperSteps >= 1

SnapshotFormat == "computwin.physical-snapshot.v1"
PlacedBaseTerms == {"leaf_b1", "leaf_b2"}
UnplacedBaseTerms == {"leaf_unused"}
AllBaseTerms == PlacedBaseTerms \cup UnplacedBaseTerms
Ports == {"eth0", "eth1"}
Budgets == {0, 1, 2}
RejectionReasons == {"None", "RackReach", "PortPool"}
ModelFormats == {"Physical", "Missing"}
Authorities == {"DiagnosticOnly", "Checked"}
SourceModes == {"OnlineWithSources", "OfflineSourceFree"}

Stages == {
    "Published",
    "Opened",
    "Normalized",
    "ProofDeclsVerified",
    "InstallationClausesVerified",
    "RackAndStockVerified",
    "AuthoredClausesReplayed",
    "FindingsRederived",
    "Admitted",
    "Rejected"
}

RejectionStages == {
    "None",
    "OpenSealed",
    "ReadNormalized",
    "VerifyProofDeclarations",
    "VerifyInstallationClauses",
    "VerifyRackAndStockSearch",
    "ReplayAuthoredClauses",
    "RederiveEngineeringFindings",
    "AdmitCheckedCertificate"
}

VARIABLES
    physical_term,
    authored_clause,
    physical_port,
    domain_decls,
    assessment,
    validation,
    seal,
    authority,
    certBoundModelId,
    sourcePresence,
    tampered,
    tamperSteps,
    stage,
    admittedAuthority,
    rejectedAt

vars == <<
    physical_term,
    authored_clause,
    physical_port,
    domain_decls,
    assessment,
    validation,
    seal,
    authority,
    certBoundModelId,
    sourcePresence,
    tampered,
    tamperSteps,
    stage,
    admittedAuthority,
    rejectedAt
>>

\* -------------------------------------------------------------------------
\* Collision-free symbolic SHA-256 digest and canonical seal construction
\* -------------------------------------------------------------------------
ArchivePayload(pTerm, aClause, pPort, dDecls, assess, validRows) ==
    <<pTerm, aClause, pPort, dDecls, assess, validRows>>

Sha256Of(payload) == <<"sha256", payload>>
ModelIdOf(digest) == <<"sha256_id", digest>>

ComputeSeal(fmt, pTerm, aClause, pPort, dDecls, assess, validRows) ==
    LET digest == Sha256Of(ArchivePayload(pTerm, aClause, pPort, dDecls, assess, validRows))
    IN [
        model_format |-> fmt,
        sha256       |-> digest,
        model_id     |-> ModelIdOf(digest)
    ]

\* Physical evidence ground truth for candidate rejection and findings replay.
PhysicalRejectionOf(idx, pPort, assess) ==
    LET cand == assess.candidates[idx]
    IN IF cand.requiresAltPort /\ pPort.actualPort # "eth1"
       THEN "PortPool"
       ELSE IF ~cand.rackReachOk
            THEN "RackReach"
            ELSE "None"

DeriveEngineeringFindings(pTerm, pPort, dDecls, assess) ==
    [
        placedCount   |-> Cardinality(pTerm.placedBases),
        proofBudget   |-> IF dDecls.present THEN dDecls.projectedBudget ELSE 0,
        feasibleCount |-> Cardinality({
            i \in DOMAIN assess.candidates :
                PhysicalRejectionOf(i, pPort, assess) = "None"
        })
    ]

\* -------------------------------------------------------------------------
\* Valid published installation baseline
\* -------------------------------------------------------------------------
ValidPhysicalTerm == [
    format               |-> SnapshotFormat,
    top                  |-> "top",
    placedBases          |-> PlacedBaseTerms,
    unplacedBases        |-> UnplacedBaseTerms,
    danglingVariant      |-> FALSE,
    sourceArtifactDigest |-> "sha256:design_v"
]

DanglingVariantPhysicalTerm == [ValidPhysicalTerm EXCEPT !.danglingVariant = TRUE]

ValidAuthoredClause == [
    portExpected |-> "eth0",
    proofBudget  |-> 1
]

ValidPhysicalPort == [
    actualPort |-> "eth0"
]

ValidDomainDecls == [
    present         |-> TRUE,
    projectedBudget |-> 1
]

ValidDerivedScopes == <<
    [bases |-> {"leaf_b1"}, hasClause |-> TRUE],
    [bases |-> {"leaf_b2"}, hasClause |-> TRUE]
>>

ForgedDerivedScopeVariants == {
    \* Partial coverage: omits placed base term "leaf_b2".
    <<[bases |-> {"leaf_b1"}, hasClause |-> TRUE]>>,
    \* Overlapping derived scopes: "leaf_b1" covered twice.
    <<[bases |-> {"leaf_b1", "leaf_b2"}, hasClause |-> TRUE],
      [bases |-> {"leaf_b1"}, hasClause |-> TRUE]>>,
    \* Unplaced 0-count base term included in active derived scope.
    <<[bases |-> {"leaf_b1"}, hasClause |-> TRUE],
      [bases |-> {"leaf_b2", "leaf_unused"}, hasClause |-> TRUE]>>,
    \* Valid partition of placed terms, but B_2 omits the projected clause.
    <<[bases |-> {"leaf_b1"}, hasClause |-> TRUE],
      [bases |-> {"leaf_b2"}, hasClause |-> FALSE]>>
}

ValidCandidates == <<
    [
        rackReachOk     |-> TRUE,
        requiresAltPort |-> FALSE,
        claimedFeasible |-> TRUE,
        claimedReason   |-> "None"
    ],
    [
        rackReachOk     |-> FALSE,
        requiresAltPort |-> FALSE,
        claimedFeasible |-> FALSE,
        claimedReason   |-> "RackReach"
    ]
>>

ForgedCandidateVariants == {
    \* Physically feasible candidate forged as infeasible without physical proof.
    <<[rackReachOk     |-> TRUE,
       requiresAltPort |-> FALSE,
       claimedFeasible |-> FALSE,
       claimedReason   |-> "RackReach"],
      ValidCandidates[2]>>,
    \* Physically infeasible candidate forged as feasible despite RackReach failure.
    <<ValidCandidates[1],
      [rackReachOk     |-> FALSE,
       requiresAltPort |-> FALSE,
       claimedFeasible |-> TRUE,
       claimedReason   |-> "None"]>>,
    \* Physically infeasible candidate cites the wrong physical rejection axis.
    <<ValidCandidates[1],
      [rackReachOk     |-> FALSE,
       requiresAltPort |-> FALSE,
       claimedFeasible |-> FALSE,
       claimedReason   |-> "PortPool"]>>
}

ValidAssessment == [
    evalPortExpected |-> "eth0",
    derivedScopes    |-> ValidDerivedScopes,
    candidates       |-> ValidCandidates
]

ValidFindings ==
    DeriveEngineeringFindings(
        ValidPhysicalTerm,
        ValidPhysicalPort,
        ValidDomainDecls,
        ValidAssessment
    )

ForgedFindings == [
    placedCount   |-> 2,
    proofBudget   |-> 0,
    feasibleCount |-> 2
]

UnresealedTamperedFindings == [
    placedCount   |-> 1,
    proofBudget   |-> 0,
    feasibleCount |-> 2
]

ValidInitialSeal ==
    ComputeSeal(
        "Physical",
        ValidPhysicalTerm,
        ValidAuthoredClause,
        ValidPhysicalPort,
        ValidDomainDecls,
        ValidAssessment,
        ValidFindings
    )

NoCertModelId == <<"no_cert", ValidInitialSeal.sha256>>
ForgedCertModelId == <<"forged_cert", ValidInitialSeal.sha256>>

\* -------------------------------------------------------------------------
\* Initial states: untampered DiagnosticOnly & Checked archives, plus
\* resealed structural-variant corruption and uncertified Checked escalation
\* so every pipeline verifier guard is exercised on reachable states.
\* -------------------------------------------------------------------------
Init ==
    /\ sourcePresence = "OnlineWithSources"
    /\ tamperSteps = 0
    /\ stage = "Published"
    /\ admittedAuthority = "None"
    /\ rejectedAt = "None"
    /\ \/ /\ physical_term = ValidPhysicalTerm
          /\ authored_clause = ValidAuthoredClause
          /\ physical_port = ValidPhysicalPort
          /\ domain_decls = ValidDomainDecls
          /\ assessment = ValidAssessment
          /\ validation = ValidFindings
          /\ seal = ValidInitialSeal
          /\ \/ /\ authority = "DiagnosticOnly"
                /\ certBoundModelId = NoCertModelId
                /\ tampered = FALSE
             \/ /\ authority = "Checked"
                /\ certBoundModelId = ValidInitialSeal.model_id
                /\ tampered = FALSE
             \/ /\ authority = "Checked"
                /\ certBoundModelId = ForgedCertModelId
                /\ tampered = TRUE
       \/ LET badFindings == DeriveEngineeringFindings(
                  DanglingVariantPhysicalTerm,
                  ValidPhysicalPort,
                  ValidDomainDecls,
                  ValidAssessment)
              badSeal == ComputeSeal(
                  "Physical",
                  DanglingVariantPhysicalTerm,
                  ValidAuthoredClause,
                  ValidPhysicalPort,
                  ValidDomainDecls,
                  ValidAssessment,
                  badFindings)
          IN /\ physical_term = DanglingVariantPhysicalTerm
             /\ authored_clause = ValidAuthoredClause
             /\ physical_port = ValidPhysicalPort
             /\ domain_decls = ValidDomainDecls
             /\ assessment = ValidAssessment
             /\ validation = badFindings
             /\ seal = badSeal
             /\ authority = "DiagnosticOnly"
             /\ certBoundModelId = NoCertModelId
             /\ tampered = TRUE

\* -------------------------------------------------------------------------
\* Environment & adversary tamper actions (enabled prior to opening seal)
\* -------------------------------------------------------------------------
RemoveSources ==
    /\ stage = "Published"
    /\ sourcePresence = "OnlineWithSources"
    /\ sourcePresence' = "OfflineSourceFree"
    /\ UNCHANGED <<
        physical_term, authored_clause, physical_port, domain_decls,
        assessment, validation, seal, authority, certBoundModelId,
        tampered, tamperSteps, stage, admittedAuthority, rejectedAt
       >>

MutateBytesWithoutReseal ==
    /\ stage = "Published"
    /\ tamperSteps < MaxTamperSteps
    /\ \/ /\ validation # UnresealedTamperedFindings
          /\ validation' = UnresealedTamperedFindings
          /\ UNCHANGED physical_term
       \/ /\ physical_term.sourceArtifactDigest = "sha256:design_v"
          /\ physical_term' = [
                physical_term EXCEPT !.sourceArtifactDigest = "sha256:corrupted_bytes"
             ]
          /\ UNCHANGED validation
    /\ tampered' = TRUE
    /\ tamperSteps' = tamperSteps + 1
    /\ UNCHANGED <<
        authored_clause, physical_port, domain_decls,
        assessment, seal, authority, certBoundModelId, sourcePresence,
        stage, admittedAuthority, rejectedAt
       >>

ResealForgedFinding ==
    /\ stage = "Published"
    /\ tamperSteps < MaxTamperSteps
    /\ validation # ForgedFindings
    /\ validation' = ForgedFindings
    /\ seal' = ComputeSeal(
        seal.model_format,
        physical_term,
        authored_clause,
        physical_port,
        domain_decls,
        assessment,
        ForgedFindings)
    /\ tampered' = TRUE
    /\ tamperSteps' = tamperSteps + 1
    /\ UNCHANGED <<
        physical_term, authored_clause, physical_port, domain_decls,
        assessment, authority, certBoundModelId, sourcePresence,
        stage, admittedAuthority, rejectedAt
       >>

ResealMutatedPortBinding ==
    /\ stage = "Published"
    /\ tamperSteps < MaxTamperSteps
    /\ physical_port.actualPort # "eth1"
    /\ LET nextPort == [physical_port EXCEPT !.actualPort = "eth1"]
       IN /\ physical_port' = nextPort
          /\ seal' = ComputeSeal(
                seal.model_format,
                physical_term,
                authored_clause,
                nextPort,
                domain_decls,
                assessment,
                validation)
    /\ tampered' = TRUE
    /\ tamperSteps' = tamperSteps + 1
    /\ UNCHANGED <<
        physical_term, authored_clause, domain_decls, assessment,
        validation, authority, certBoundModelId, sourcePresence,
        stage, admittedAuthority, rejectedAt
       >>

ResealMutatedAuthoredClause ==
    /\ stage = "Published"
    /\ tamperSteps < MaxTamperSteps
    /\ \E mutated \in {
        [authored_clause EXCEPT !.proofBudget = 2],
        [authored_clause EXCEPT !.portExpected = "eth1"]
       } :
        /\ mutated # authored_clause
        /\ authored_clause' = mutated
        /\ seal' = ComputeSeal(
            seal.model_format,
            physical_term,
            mutated,
            physical_port,
            domain_decls,
            assessment,
            validation)
    /\ tampered' = TRUE
    /\ tamperSteps' = tamperSteps + 1
    /\ UNCHANGED <<
        physical_term, physical_port, domain_decls, assessment,
        validation, authority, certBoundModelId, sourcePresence,
        stage, admittedAuthority, rejectedAt
       >>

ResealForgedDerivedScope ==
    /\ stage = "Published"
    /\ tamperSteps < MaxTamperSteps
    /\ assessment.derivedScopes = ValidDerivedScopes
    /\ \E forgedScopes \in ForgedDerivedScopeVariants :
        LET nextAssess == [assessment EXCEPT !.derivedScopes = forgedScopes]
        IN /\ assessment' = nextAssess
           /\ seal' = ComputeSeal(
                seal.model_format,
                physical_term,
                authored_clause,
                physical_port,
                domain_decls,
                nextAssess,
                validation)
    /\ tampered' = TRUE
    /\ tamperSteps' = tamperSteps + 1
    /\ UNCHANGED <<
        physical_term, authored_clause, physical_port, domain_decls,
        validation, authority, certBoundModelId, sourcePresence,
        stage, admittedAuthority, rejectedAt
       >>

ResealForgedInfeasibleCandidate ==
    /\ stage = "Published"
    /\ tamperSteps < MaxTamperSteps
    /\ assessment.candidates = ValidCandidates
    /\ \E forgedCands \in ForgedCandidateVariants :
        LET nextAssess == [assessment EXCEPT !.candidates = forgedCands]
        IN /\ assessment' = nextAssess
           /\ seal' = ComputeSeal(
                seal.model_format,
                physical_term,
                authored_clause,
                physical_port,
                domain_decls,
                nextAssess,
                validation)
    /\ tampered' = TRUE
    /\ tamperSteps' = tamperSteps + 1
    /\ UNCHANGED <<
        physical_term, authored_clause, physical_port, domain_decls,
        validation, authority, certBoundModelId, sourcePresence,
        stage, admittedAuthority, rejectedAt
       >>

OmitModelFormat ==
    /\ stage = "Published"
    /\ tamperSteps < MaxTamperSteps
    /\ seal.model_format = "Physical"
    /\ seal' = [seal EXCEPT !.model_format = "Missing"]
    /\ tampered' = TRUE
    /\ tamperSteps' = tamperSteps + 1
    /\ UNCHANGED <<
        physical_term, authored_clause, physical_port, domain_decls,
        assessment, validation, authority, certBoundModelId,
        sourcePresence, stage, admittedAuthority, rejectedAt
       >>

\* -------------------------------------------------------------------------
\* Procedural verifier checks (mirroring `physical.rs` & `validate_term.rs`)
\* -------------------------------------------------------------------------
OpenSealedCheck ==
    LET expectedDigest == Sha256Of(ArchivePayload(
            physical_term, authored_clause, physical_port,
            domain_decls, assessment, validation))
    IN /\ seal.model_format = "Physical"
       /\ seal.sha256 = expectedDigest
       /\ seal.model_id = ModelIdOf(expectedDigest)
       /\ physical_term.format = SnapshotFormat

ReadNormalizedCheck ==
    /\ physical_term.top = "top"
    /\ ~physical_term.danglingVariant
    /\ physical_term.placedBases # {}
    /\ physical_term.placedBases \cap physical_term.unplacedBases = {}

VerifyProofDeclarationsCheck ==
    /\ (authored_clause.proofBudget > 0 => domain_decls.present)
    /\ authored_clause.proofBudget =
        IF domain_decls.present THEN domain_decls.projectedBudget ELSE 0

VerifyInstallationClausesCheck ==
    /\ authored_clause.portExpected = assessment.evalPortExpected
    /\ Len(assessment.derivedScopes) > 0
    /\ \A i \in DOMAIN assessment.derivedScopes :
        /\ assessment.derivedScopes[i].bases # {}
        /\ assessment.derivedScopes[i].bases \subseteq physical_term.placedBases
        /\ assessment.derivedScopes[i].hasClause
    /\ \A i, j \in DOMAIN assessment.derivedScopes :
        i < j => assessment.derivedScopes[i].bases \cap assessment.derivedScopes[j].bases = {}
    /\ UNION {
        assessment.derivedScopes[i].bases : i \in DOMAIN assessment.derivedScopes
       } = physical_term.placedBases

VerifyRackAndStockSearchCheck ==
    \A i \in DOMAIN assessment.candidates :
        LET proofReason == PhysicalRejectionOf(i, physical_port, assessment)
            cand == assessment.candidates[i]
        IN IF cand.claimedFeasible
           THEN proofReason = "None" /\ cand.claimedReason = "None"
           ELSE proofReason # "None" /\ cand.claimedReason = proofReason

ReplayAuthoredClausesCheck ==
    physical_port.actualPort = authored_clause.portExpected

RederiveEngineeringFindingsCheck ==
    validation = DeriveEngineeringFindings(
        physical_term, physical_port, domain_decls, assessment)

AdmitCheckedCertificateCheck ==
    authority = "Checked" => certBoundModelId = seal.model_id

\* -------------------------------------------------------------------------
\* Verification pipeline transitions
\* -------------------------------------------------------------------------
OpenSealed ==
    /\ stage = "Published"
    /\ IF OpenSealedCheck
       THEN /\ stage' = "Opened"
            /\ UNCHANGED rejectedAt
       ELSE /\ stage' = "Rejected"
            /\ rejectedAt' = "OpenSealed"
    /\ UNCHANGED <<
        physical_term, authored_clause, physical_port, domain_decls,
        assessment, validation, seal, authority, certBoundModelId,
        sourcePresence, tampered, tamperSteps, admittedAuthority
       >>

ReadNormalized ==
    /\ stage = "Opened"
    /\ IF ReadNormalizedCheck
       THEN /\ stage' = "Normalized"
            /\ UNCHANGED rejectedAt
       ELSE /\ stage' = "Rejected"
            /\ rejectedAt' = "ReadNormalized"
    /\ UNCHANGED <<
        physical_term, authored_clause, physical_port, domain_decls,
        assessment, validation, seal, authority, certBoundModelId,
        sourcePresence, tampered, tamperSteps, admittedAuthority
       >>

VerifyProofDeclarations ==
    /\ stage = "Normalized"
    /\ IF VerifyProofDeclarationsCheck
       THEN /\ stage' = "ProofDeclsVerified"
            /\ UNCHANGED rejectedAt
       ELSE /\ stage' = "Rejected"
            /\ rejectedAt' = "VerifyProofDeclarations"
    /\ UNCHANGED <<
        physical_term, authored_clause, physical_port, domain_decls,
        assessment, validation, seal, authority, certBoundModelId,
        sourcePresence, tampered, tamperSteps, admittedAuthority
       >>

VerifyInstallationClauses ==
    /\ stage = "ProofDeclsVerified"
    /\ IF VerifyInstallationClausesCheck
       THEN /\ stage' = "InstallationClausesVerified"
            /\ UNCHANGED rejectedAt
       ELSE /\ stage' = "Rejected"
            /\ rejectedAt' = "VerifyInstallationClauses"
    /\ UNCHANGED <<
        physical_term, authored_clause, physical_port, domain_decls,
        assessment, validation, seal, authority, certBoundModelId,
        sourcePresence, tampered, tamperSteps, admittedAuthority
       >>

VerifyRackAndStockSearch ==
    /\ stage = "InstallationClausesVerified"
    /\ IF VerifyRackAndStockSearchCheck
       THEN /\ stage' = "RackAndStockVerified"
            /\ UNCHANGED rejectedAt
       ELSE /\ stage' = "Rejected"
            /\ rejectedAt' = "VerifyRackAndStockSearch"
    /\ UNCHANGED <<
        physical_term, authored_clause, physical_port, domain_decls,
        assessment, validation, seal, authority, certBoundModelId,
        sourcePresence, tampered, tamperSteps, admittedAuthority
       >>

ReplayAuthoredClauses ==
    /\ stage = "RackAndStockVerified"
    /\ IF ReplayAuthoredClausesCheck
       THEN /\ stage' = "AuthoredClausesReplayed"
            /\ UNCHANGED rejectedAt
       ELSE /\ stage' = "Rejected"
            /\ rejectedAt' = "ReplayAuthoredClauses"
    /\ UNCHANGED <<
        physical_term, authored_clause, physical_port, domain_decls,
        assessment, validation, seal, authority, certBoundModelId,
        sourcePresence, tampered, tamperSteps, admittedAuthority
       >>

RederiveEngineeringFindings ==
    /\ stage = "AuthoredClausesReplayed"
    /\ IF RederiveEngineeringFindingsCheck
       THEN /\ stage' = "FindingsRederived"
            /\ UNCHANGED rejectedAt
       ELSE /\ stage' = "Rejected"
            /\ rejectedAt' = "RederiveEngineeringFindings"
    /\ UNCHANGED <<
        physical_term, authored_clause, physical_port, domain_decls,
        assessment, validation, seal, authority, certBoundModelId,
        sourcePresence, tampered, tamperSteps, admittedAuthority
       >>

AdmitCheckedCertificate ==
    /\ stage = "FindingsRederived"
    /\ IF AdmitCheckedCertificateCheck
       THEN /\ stage' = "Admitted"
            /\ admittedAuthority' = authority
            /\ UNCHANGED rejectedAt
       ELSE /\ stage' = "Rejected"
            /\ UNCHANGED admittedAuthority
            /\ rejectedAt' = "AdmitCheckedCertificate"
    /\ UNCHANGED <<
        physical_term, authored_clause, physical_port, domain_decls,
        assessment, validation, seal, authority, certBoundModelId,
        sourcePresence, tampered, tamperSteps
       >>

Done ==
    /\ stage \in {"Admitted", "Rejected"}
    /\ UNCHANGED vars

VerificationNext ==
    \/ OpenSealed
    \/ ReadNormalized
    \/ VerifyProofDeclarations
    \/ VerifyInstallationClauses
    \/ VerifyRackAndStockSearch
    \/ ReplayAuthoredClauses
    \/ RederiveEngineeringFindings
    \/ AdmitCheckedCertificate

Next ==
    \/ RemoveSources
    \/ MutateBytesWithoutReseal
    \/ ResealForgedFinding
    \/ ResealMutatedPortBinding
    \/ ResealMutatedAuthoredClause
    \/ ResealForgedDerivedScope
    \/ ResealForgedInfeasibleCandidate
    \/ OmitModelFormat
    \/ OpenSealed
    \/ ReadNormalized
    \/ VerifyProofDeclarations
    \/ VerifyInstallationClauses
    \/ VerifyRackAndStockSearch
    \/ ReplayAuthoredClauses
    \/ RederiveEngineeringFindings
    \/ AdmitCheckedCertificate
    \/ Done

Spec == Init /\ [][Next]_vars /\ WF_vars(VerificationNext)

\* -------------------------------------------------------------------------
\* Declarative safety invariants (stated independently of procedural steps)
\* -------------------------------------------------------------------------
TypeOK ==
    /\ physical_term.format = SnapshotFormat
    /\ physical_term.top = "top"
    /\ physical_term.placedBases \subseteq AllBaseTerms
    /\ physical_term.unplacedBases \subseteq AllBaseTerms
    /\ physical_term.danglingVariant \in BOOLEAN
    /\ physical_term.sourceArtifactDigest \in {"sha256:design_v", "sha256:corrupted_bytes"}
    /\ authored_clause.portExpected \in Ports
    /\ authored_clause.proofBudget \in Budgets
    /\ physical_port.actualPort \in Ports
    /\ domain_decls.present \in BOOLEAN
    /\ domain_decls.projectedBudget \in Budgets
    /\ assessment.evalPortExpected \in Ports
    /\ Len(assessment.derivedScopes) \in 1..2
    /\ \A i \in DOMAIN assessment.derivedScopes :
        /\ assessment.derivedScopes[i].bases \subseteq AllBaseTerms
        /\ assessment.derivedScopes[i].hasClause \in BOOLEAN
    /\ Len(assessment.candidates) = 2
    /\ \A i \in DOMAIN assessment.candidates :
        /\ assessment.candidates[i].rackReachOk \in BOOLEAN
        /\ assessment.candidates[i].requiresAltPort \in BOOLEAN
        /\ assessment.candidates[i].claimedFeasible \in BOOLEAN
        /\ assessment.candidates[i].claimedReason \in RejectionReasons
    /\ validation.placedCount \in 0..Cardinality(AllBaseTerms)
    /\ validation.proofBudget \in Budgets
    /\ validation.feasibleCount \in 0..2
    /\ seal.model_format \in ModelFormats
    /\ authority \in Authorities
    /\ sourcePresence \in SourceModes
    /\ tampered \in BOOLEAN
    /\ tamperSteps \in 0..MaxTamperSteps
    /\ stage \in Stages
    /\ admittedAuthority \in {"None"} \cup Authorities
    /\ rejectedAt \in RejectionStages
    /\ (stage = "Admitted" <=> admittedAuthority # "None")
    /\ (stage = "Rejected" <=> rejectedAt # "None")

\* Independent declarative consistency predicates over archive state.
SealBytesMatch ==
    /\ seal.model_format = "Physical"
    /\ LET digest == Sha256Of(ArchivePayload(
            physical_term, authored_clause, physical_port,
            domain_decls, assessment, validation))
       IN /\ seal.sha256 = digest
          /\ seal.model_id = ModelIdOf(digest)

NormalizedTermsSound ==
    /\ ~physical_term.danglingVariant
    /\ physical_term.placedBases # {}
    /\ physical_term.placedBases \cap physical_term.unplacedBases = {}

PortBindingMatchesAuthored ==
    physical_port.actualPort = authored_clause.portExpected

AuthoredClausesMatchEvidence ==
    /\ domain_decls.present
    /\ authored_clause.proofBudget = domain_decls.projectedBudget
    /\ authored_clause.portExpected = assessment.evalPortExpected

DerivedBlockCoverageSound ==
    /\ \A t \in physical_term.placedBases :
        Cardinality({
            i \in DOMAIN assessment.derivedScopes :
                t \in assessment.derivedScopes[i].bases
        }) = 1
    /\ \A i \in DOMAIN assessment.derivedScopes :
        /\ assessment.derivedScopes[i].bases # {}
        /\ assessment.derivedScopes[i].bases \subseteq physical_term.placedBases
        /\ assessment.derivedScopes[i].hasClause

InfeasibleCandidatesSound ==
    \A i \in DOMAIN assessment.candidates :
        LET cand == assessment.candidates[i]
            actualReason == PhysicalRejectionOf(i, physical_port, assessment)
        IN /\ (cand.claimedFeasible <=> actualReason = "None")
           /\ (cand.claimedFeasible => cand.claimedReason = "None")
           /\ (~cand.claimedFeasible => cand.claimedReason = actualReason)

FindingsMatchPhysicalEvidence ==
    validation = DeriveEngineeringFindings(
        physical_term, physical_port, domain_decls, assessment)

CertificateAuthoritySound ==
    /\ admittedAuthority = authority
    /\ (admittedAuthority = "Checked" => certBoundModelId = seal.model_id)

\* No tampered archive (even coherently resealed with recomputed SHA-256) ever
\* reaches `Admitted` when its stored finding, port binding, authored clause,
\* derived block coverage, infeasible candidate claim, normalized term table,
\* or certificate binding diverges from the physical evidence.
SoundOfflineAdmission ==
    stage = "Admitted" =>
        /\ SealBytesMatch
        /\ NormalizedTermsSound
        /\ PortBindingMatchesAuthored
        /\ AuthoredClausesMatchEvidence
        /\ DerivedBlockCoverageSound
        /\ InfeasibleCandidatesSound
        /\ FindingsMatchPhysicalEvidence
        /\ CertificateAuthoritySound

\* Any seal missing `model_format = "Physical"` is rejected at `OpenSealed`.
FormatExclusivity ==
    seal.model_format # "Physical" =>
        /\ stage \in {"Published", "Rejected"}
        /\ (stage = "Rejected" => rejectedAt = "OpenSealed")

\* An untampered `Checked` physical archive is never rejected (even after
\* `RemoveSources`) and preserves `Checked` authority whenever admitted.
SourceFreeCheckedPreservation ==
    (~tampered /\ authority = "Checked") =>
        /\ stage # "Rejected"
        /\ (stage = "Admitted" => admittedAuthority = "Checked")

\* Temporal properties: every run decides, and every opened untampered
\* source-free `Checked` archive transitions to `Admitted("Checked")`.
PipelineTerminates == <>(stage \in {"Admitted", "Rejected"})

OfflineCheckedEventuallyAdmitted ==
    []((stage = "Opened" /\ ~tampered /\ authority = "Checked"
        /\ sourcePresence = "OfflineSourceFree")
       => <>(stage = "Admitted" /\ admittedAuthority = "Checked"))
=============================================================================
