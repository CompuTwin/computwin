--------------------------- MODULE TierSelection ----------------------------
(*
 * Bounded composition contract for production tier-count selection
 * (RT-ARCH-077), refining the scope of IntentExpansion.tla.
 *
 * IntentExpansion models only the unconstrained arithmetic ceiling.
 * Production native solving (crates/fabric-expand/src/solver.rs) also
 * applies authored count lattices (fixed / stepped ranges), leaf placement
 * (rack multiples, minimum switches per scope, balanced ownership across
 * planes when racks are shared, per-plane rack multiples under physical
 * isolation), topology-family equations (an exact router count with
 * reserved link ports; Dragonfly groups whose global ports are derived from
 * the group count) and soft preferences, then selects the least feasible
 * solution under the versioned objective order of RT-ARCH-076
 * (crates/fabric-expand/src/tier_objective.rs):
 *
 *   <<aggregate preference distance, total cost, tier ports, tie vector>>
 *
 * Here leaf/spine radices are fixed per model, so tier ports are constant
 * and the tie vector reduces to the per-plane leaf counts followed by the
 * per-plane spine counts.
 *
 * Topology families are normalized by production into exactly one
 * topology-node tier with no uplinks and no spine
 * (crates/fabric-expand/src/intent_resolution/mod.rs,
 * normalized_topology_constraints). The model keeps that shape: under
 * "exact" or "dragonfly" the spine counts are zero (no spine tier exists),
 * the tier has no uplinks, and its endpoint-facing downlinks are the fixed
 * radix minus the ports reserved for topology links. Dragonfly group and
 * global-port preferences are not modeled; both fields are equality
 * determined by the selected count.
 *
 * Init enumerates every bounded configuration and selects its solution by
 * staged minimization (one objective component at a time, as the exact
 * production minimizer pins objectives in order). Invariants then prove,
 * against an independent global lexicographic comparison over the complete
 * bounded feasible set, that the selection is feasible, optimal and unique,
 * that the capacity ceiling at the selected downlinks is a universal lower
 * bound, and that the arithmetic-ceiling equality holds exactly when no
 * raising obligation is present. Every authored lattice is bounded by
 * MaxLeaf (the model's Auto lattice is 1..MaxLeaf), every topology count is
 * at most MaxLeaf, and the spine domain strictly exceeds the largest spine
 * count any leaf population can need, so the candidate domain is exhaustive
 * for every modeled obligation; SelectionInsideBound additionally shows the
 * Auto CLOS optimum is never truncated by MaxLeaf. This is not a refinement
 * proof of Z3.
 *)

EXTENDS Naturals, FiniteSets, Sequences

CONSTANTS
    DemandChoices,       \* Set of <<plane1, plane2>> endpoint demands (> 0)
    LeafDown,            \* Fixed CLOS leaf downlinks per switch
    LeafUp,              \* Fixed CLOS leaf uplinks per switch
    LeafPorts,           \* Fixed leaf effective ports (= LeafDown + LeafUp)
    SpineDown,           \* Fixed spine downlinks per switch (top tier)
    SpinePorts,          \* Fixed spine effective ports
    MaxLeaf,             \* Bounded leaf-count candidate domain 1..MaxLeaf
    MaxSpine,            \* Bounded spine-count candidate domain 0..MaxSpine
    LatticeChoices,      \* Set of <<min, max, step>> authored leaf-count lattices
    PlacementChoices,    \* Subset of {"none", "shared", "isolated"}
    RackMultipleChoices, \* Switches per rack used by placement
    MinimumChoices,      \* Minimum leaf switches per placement scope
    PreferenceChoices,   \* Preferred per-plane leaf count; 0 = no preference
    TopologyChoices,     \* Subset of {"clos", "exact", "dragonfly"}
    ExactCount,          \* Exact topology router count (Torus, Hypercube, fixed Dragonfly)
    ExactReserved,       \* Ports each exact-topology router reserves for topology links
    DfSwitchesPerGroup,  \* Dragonfly switches per group (fixed by production)
    DfInterGroupLinks,   \* Dragonfly links between each pair of groups (fixed)
    DfMaxGroups          \* Dragonfly Auto group bound (production auto_group_max)

ASSUME LeafDown > 0 /\ SpineDown > 0 /\ LeafUp > 0
ASSUME LeafDown + LeafUp = LeafPorts
ASSUME \A lat \in LatticeChoices : lat[3] > 0 /\ 1 <= lat[1] /\ lat[2] <= MaxLeaf
ASSUME (MaxLeaf * LeafUp + SpineDown - 1) \div SpineDown < MaxSpine
ASSUME ExactCount >= 1 /\ ExactCount <= MaxLeaf /\ ExactReserved < LeafPorts
ASSUME DfSwitchesPerGroup >= 1 /\ DfInterGroupLinks >= 1
ASSUME DfInterGroupLinks <= DfSwitchesPerGroup
ASSUME DfMaxGroups >= 2 /\ DfMaxGroups * DfSwitchesPerGroup <= MaxLeaf

VARIABLES
    demand, lattice, placement, rackMultiple, minimum, prefer, topology,
    rejected, leaf, spine, winners, done

vars == <<demand, lattice, placement, rackMultiple, minimum, prefer, topology,
          rejected, leaf, spine, winners, done>>

Planes == 1..2

\* The unconstrained Auto lattice of this bounded model.
AutoLattice == <<1, MaxLeaf, 1>>

Ceil(a, b) == (a + b - 1) \div b
Abs(a, b) == IF a >= b THEN a - b ELSE b - a
Min(a, b) == IF a <= b THEN a ELSE b
Sum(f) == f[1] + f[2]

\* lat = <<min, max, step>>
InLattice(v, lat) == v >= lat[1] /\ v <= lat[2] /\ (v - lat[1]) % lat[3] = 0

\* Production shared-rack ownership: plane p receives base + (p < remainder),
\* so plane 1 never has fewer owners than plane 2 and they differ by <= 1.
Balanced(c) == c[1] = c[2] \/ c[1] = c[2] + 1

\* Dragonfly: every plane's count is groups * switches_per_group, and each
\* switch reserves (switches_per_group - 1) intra-group ports plus the
\* balanced global ports min(groups - 1, ceil(groups * links / spg))
\* (solver.rs, TierTopologyConstraint::Dragonfly).
DfGroups(c) == c[1] \div DfSwitchesPerGroup
DfGlobal(g) == Min(g - 1, (g * DfInterGroupLinks + DfSwitchesPerGroup - 1) \div DfSwitchesPerGroup)
DfReserved(g) == (DfSwitchesPerGroup - 1) + DfGlobal(g)

\* Endpoint-facing downlinks and uplinks of the bottom tier under each
\* topology. CLOS keeps the fixed split; topology-node tiers have no uplinks
\* and give up their reserved link ports.
Down(topo, c) ==
    CASE topo = "clos"      -> LeafDown
      [] topo = "exact"     -> LeafPorts - ExactReserved
      [] topo = "dragonfly" -> LeafPorts - DfReserved(DfGroups(c))
Up(topo) == IF topo = "clos" THEN LeafUp ELSE 0

Candidates ==
    {[c |-> lc, s |-> sc] : lc \in [Planes -> 1..MaxLeaf], sc \in [Planes -> 0..MaxSpine]}

\* Topology-family count equations (solver.rs asserts count = exact_count for
\* every plane; Dragonfly asserts count = groups * switches_per_group with
\* 2 <= groups <= auto_group_max and the derived global ports).
TopologyCount(x, topo) ==
    CASE topo = "clos"      -> \A p \in Planes : x.s[p] >= 1
      [] topo = "exact"     -> /\ \A p \in Planes : x.c[p] = ExactCount
                               /\ x.s = [p \in Planes |-> 0]
      [] topo = "dragonfly" -> /\ \A p \in Planes : x.c[p] = x.c[1]
                               /\ x.c[1] % DfSwitchesPerGroup = 0
                               /\ DfGroups(x.c) >= 2
                               /\ DfGroups(x.c) <= DfMaxGroups
                               /\ Down(topo, x.c) > 0
                               /\ x.s = [p \in Planes |-> 0]

Feasible(x, d, lat, pl, k, m, topo) ==
    /\ TopologyCount(x, topo)
    /\ \A p \in Planes : x.c[p] * Down(topo, x.c) >= d[p]
    /\ \A p \in Planes : x.c[p] * Up(topo) <= x.s[p] * SpineDown
    /\ \A p \in Planes : InLattice(x.c[p], lat)
    /\ CASE pl = "none"     -> TRUE
         [] pl = "shared"   -> Sum(x.c) % k = 0 /\ Balanced(x.c) /\ Sum(x.c) >= m
         [] pl = "isolated" -> (\A p \in Planes : x.c[p] % k = 0) /\ Sum(x.c) >= m

Preference(x, pf) == IF pf = 0 THEN 0 ELSE Abs(x.c[1], pf) + Abs(x.c[2], pf)
Cost(x) == Sum(x.c) * LeafPorts + Sum(x.s) * SpinePorts

\* RT-ARCH-076 objective restricted to fixed radices (constant ports/splits).
Objective(x, pf) == <<Preference(x, pf), Cost(x), x.c[1], x.c[2], x.s[1], x.s[2]>>
ObjectiveWidth == 6

RECURSIVE LexLeqFrom(_, _, _)
LexLeqFrom(a, b, i) ==
    IF i > Len(a) THEN TRUE
    ELSE IF a[i] < b[i] THEN TRUE
    ELSE IF a[i] > b[i] THEN FALSE
    ELSE LexLeqFrom(a, b, i + 1)
LexLeq(a, b) == LexLeqFrom(a, b, 1)

\* Staged minimization: keep the minimizers of component i, then i + 1.
Stage(S, i, pf) ==
    LET values == {Objective(x, pf)[i] : x \in S}
        least == CHOOSE v \in values : \A w \in values : v <= w
    IN {x \in S : Objective(x, pf)[i] = least}
RECURSIVE Staged(_, _, _)
Staged(S, i, pf) == IF i > ObjectiveWidth THEN S ELSE Staged(Stage(S, i, pf), i + 1, pf)

FeasibleSet(d, lat, pl, k, m, topo) == {x \in Candidates : Feasible(x, d, lat, pl, k, m, topo)}

Zero == [p \in Planes |-> 0]

Init ==
    \E d \in DemandChoices, lat \in LatticeChoices, pl \in PlacementChoices,
      k \in RackMultipleChoices, m \in MinimumChoices, pf \in PreferenceChoices,
      topo \in TopologyChoices :
        LET F == FeasibleSet(d, lat, pl, k, m, topo)
            W == Staged(F, 1, pf)
        IN /\ demand = d
           /\ lattice = lat
           /\ placement = pl
           /\ rackMultiple = k
           /\ minimum = m
           /\ prefer = pf
           /\ topology = topo
           /\ rejected = (F = {})
           /\ winners = Cardinality(W)
           /\ done = TRUE
           /\ IF W = {}
              THEN leaf = Zero /\ spine = Zero
              ELSE \E w \in W : leaf = w.c /\ spine = w.s

Next == UNCHANGED vars

Spec == Init /\ [][Next]_vars

Selected == [c |-> leaf, s |-> spine]
CurrentFeasible == FeasibleSet(demand, lattice, placement, rackMultiple, minimum, topology)

-----------------------------------------------------------------------------
TypeOK ==
    /\ leaf \in [Planes -> 0..MaxLeaf]
    /\ spine \in [Planes -> 0..MaxSpine]
    /\ topology \in {"clos", "exact", "dragonfly"}
    /\ rejected \in BOOLEAN
    /\ winners \in Nat
    /\ done \in BOOLEAN

\* The Auto CLOS optimum is strictly inside the leaf bound and every selected
\* spine count is strictly inside the spine bound, so larger counts would only
\* increase cost (and preference distance beyond any modeled preference).
\* Topology counts are equality-determined inside 1..MaxLeaf by ASSUME.
SelectionInsideBound ==
    ~rejected =>
        /\ (lattice = AutoLattice /\ topology = "clos") => \A p \in Planes : leaf[p] < MaxLeaf
        /\ \A p \in Planes : spine[p] < MaxSpine

\* Topology-node tiers are the only tier: no spine exists.
TopologyHasNoSpine == (~rejected /\ topology /= "clos") => spine = Zero

\* Feasibility first: the selected solution satisfies every modeled obligation.
SelectedFeasible == ~rejected => Selected \in CurrentFeasible

\* No admissible candidate has a lexicographically better objective tuple.
SelectedLexicographicallyOptimal ==
    ~rejected => \A y \in CurrentFeasible : LexLeq(Objective(Selected, prefer), Objective(y, prefer))

\* The complete objective (including the tie vector) has one minimizer.
SelectionUnique == ~rejected => winners = 1

\* Universal: the capacity ceiling at the selected downlinks is a lower bound
\* on every production count.
CapacityLowerBound ==
    ~rejected =>
        \A p \in Planes :
            /\ leaf[p] >= Ceil(demand[p], Down(topology, leaf))
            /\ spine[p] >= Ceil(leaf[p] * Up(topology), SpineDown)

\* Applicability predicate of the arithmetic-ceiling theorem: no count
\* lattice, placement, isolation, preference or topology obligation that can
\* raise a count above Ceil(demand, downlinks). Each conjunct is load-bearing:
\* check_intent_contracts.py deletes them one at a time and requires a
\* concrete counterexample to UnconstrainedCountMinimal for each, and
\* tier_canonical_order_tests.rs maps every TierProblem field to one of them
\* or proves it cannot raise a count.
UnconstrainedAutoClos ==
    /\ lattice = AutoLattice
    /\ placement = "none"
    /\ prefer = 0
    /\ topology = "clos"

\* Conditional: only unconstrained Auto CLOS counts equal the ceiling.
UnconstrainedCountMinimal ==
    (~rejected /\ UnconstrainedAutoClos) =>
        \A p \in Planes :
            /\ leaf[p] = Ceil(demand[p], LeafDown)
            /\ spine[p] = Ceil(leaf[p] * LeafUp, SpineDown)

\* The retired unconditional claim. It is NOT a production theorem; the
\* contract checker requires concrete counterexamples to it for placement,
\* stepped-range, fixed-count, shared-ownership, preference, exact-topology
\* and Dragonfly witnesses.
UnguardedCountMinimal ==
    ~rejected => \A p \in Planes : leaf[p] = Ceil(demand[p], LeafDown)

=============================================================================
