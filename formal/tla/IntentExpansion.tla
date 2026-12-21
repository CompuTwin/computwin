--------------------------- MODULE IntentExpansion ----------------------------
(*
 * TLA+ specification for the intent expansion tier-resolution algorithm.
 *
 * Models the core arithmetic in
 * crates/fabric-expand/src/intent_resolution/mod.rs: given port counts,
 * oversubscription ratios, endpoint counts, and NIC counts, the algorithm
 * resolves concrete per-tier configurations (port splits, switch counts,
 * demand propagation) bottom-up through an N-tier CLOS fabric.
 *
 * This is a single-step computation — there is no state machine.  TLC
 * explores all combinations of the input constants via Init; Next is
 * UNCHANGED.  Every reachable state corresponds to one possible intent
 * expansion result, and every invariant is checked across all of them.
 *
 * Oversubscription encoding: TLA+ has no floats.  Oversub ratios are
 * stored as integers × 100.  For example oversub 3.0 → 300.  The Rust
 * formula  floor(ports * oversub / (oversub + 1.0))  becomes
 *          (ports * os) \div (os + 100)
 * where \div is integer division (floor for positive operands).
 *
 * Corresponds to: crates/fabric-expand/src/intent_resolution/mod.rs
 * (tier demand and count resolution)
 *
 * This is an ideal integer-arithmetic contract, not a refinement proof of
 * native Z3 resolution, floating-point ratios, machine-width arithmetic,
 * physical placement, or the complete topology compiler. Its count
 * minimality theorem is scoped to unconstrained Auto CLOS
 * (UnconstrainedAutoClos); CapacityLowerBound is the universal theorem.
 * TierSelection.tla models count lattices, placement, isolation and
 * preference selection under the RT-ARCH-076 objective order.
 *)

EXTENDS Naturals, Sequences

CONSTANTS
    NumTiers,           \* Number of fabric tiers (2 or 3)
    PortChoices,        \* Set of port-count values, e.g. {32, 64}
    OversubChoices,     \* Set of oversub ratios × 100, e.g. {100, 200, 300}
    EndpointChoices,    \* Set of endpoint counts, e.g. {32, 64, 128}
    NicChoices          \* Set of NICs per endpoint, e.g. {1, 2, 4}

VARIABLES
    ports,      \* Function: tier index (1..NumTiers) -> port count
    oversub,    \* Function: tier index (1..NumTiers) -> oversub × 100
    downlink,   \* Function: tier index (1..NumTiers) -> downlink port count
    uplink,     \* Function: tier index (1..NumTiers) -> uplink port count
    count,      \* Function: tier index (1..NumTiers) -> switch count
    demand,     \* Function: tier index (1..NumTiers) -> demand (NICs or uplinks feeding in)
    endpoints,  \* Scalar: number of endpoints
    nics,       \* Scalar: NICs per endpoint
    rejected,   \* Boolean: whether this configuration is rejected
    done        \* Boolean: computation complete (always TRUE after Init)

vars == <<ports, oversub, downlink, uplink, count, demand, endpoints, nics, rejected, done>>

Tiers == 1..NumTiers

-----------------------------------------------------------------------------
(* Helper: ceiling division for positive integers.                           *)
(*   Ceil(a, b) == ceiling(a / b)  for a >= 0, b > 0                       *)

Ceil(a, b) == (a + b - 1) \div b

-----------------------------------------------------------------------------
(* Recursive operator to compute demand and count arrays bottom-up.          *)
(*                                                                           *)
(* Returns a sequence of length 2 * (NumTiers - tier + 1):                  *)
(*   <<demand[tier], count[tier], demand[tier+1], count[tier+1], ...>>      *)
(*                                                                           *)
(* The sequential dependency is:                                             *)
(*   demand[1] = endpoints * nics                                           *)
(*   demand[i] = count[i-1] * uplink[i-1]   for i > 1                      *)
(*   count[i]  = Ceil(demand[i], downlink[i])  if downlink[i] > 0, else 0  *)

RECURSIVE ComputeDemandCount(_, _, _, _, _)
ComputeDemandCount(tier, epNics, dl, ul, prevCount) ==
    IF tier > NumTiers
    THEN <<>>
    ELSE LET
        d == IF tier = 1 THEN epNics
             ELSE prevCount * ul[tier - 1]
        c == IF dl[tier] > 0 THEN Ceil(d, dl[tier])
             ELSE 0
        rest == ComputeDemandCount(tier + 1, epNics, dl, ul, c)
    IN <<d, c>> \o rest

-----------------------------------------------------------------------------
(* Extract demand for tier t from the flat <<d1,c1,d2,c2,...>> sequence.     *)
(*   Index of demand[t] = 2*(t-1) + 1                                       *)

DemandFrom(seq, t) == seq[2 * (t - 1) + 1]
CountFrom(seq, t)  == seq[2 * (t - 1) + 2]

-----------------------------------------------------------------------------
(* Initial state: choose ports, oversub, endpoints, nics from the constant  *)
(* sets, then deterministically compute everything else.                     *)

Init ==
    \E ep \in EndpointChoices :
    \E nc \in NicChoices :
    \E pf \in [Tiers -> PortChoices] :
    \E os \in [Tiers -> OversubChoices] :
        LET
            \* ── Port split ──
            \* For non-top tiers: downlink = floor(ports * oversub / (oversub + 1))
            \* For top tier: downlink = ports, uplink = 0
            dl == [t \in Tiers |->
                IF t = NumTiers
                THEN pf[t]
                ELSE (pf[t] * os[t]) \div (os[t] + 100)]
            ul == [t \in Tiers |->
                IF t = NumTiers
                THEN 0
                ELSE pf[t] - dl[t]]

            \* ── Rejection check ──
            \* Reject if any tier has < 2 ports, or if port split yields
            \* 0 downlinks or 0 uplinks for a non-top tier.
            badPorts == \E t \in Tiers : pf[t] < 2
            badSplit == \E t \in Tiers :
                /\ t /= NumTiers
                /\ (dl[t] = 0 \/ ul[t] = 0)
            rej == badPorts \/ badSplit

            \* ── Demand / count computation ──
            epNics == ep * nc
            dcSeq == ComputeDemandCount(1, epNics, dl, ul, 0)
            dm == [t \in Tiers |-> DemandFrom(dcSeq, t)]
            ct == [t \in Tiers |-> CountFrom(dcSeq, t)]
        IN
            /\ endpoints = ep
            /\ nics      = nc
            /\ ports     = pf
            /\ oversub   = os
            /\ downlink  = dl
            /\ uplink    = ul
            /\ demand    = dm
            /\ count     = ct
            /\ rejected  = rej
            /\ done      = TRUE

-----------------------------------------------------------------------------
(* No state transitions — this is a single-step computation.                 *)

Next == UNCHANGED vars

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
(* Type invariant                                                            *)

TypeOK ==
    /\ ports    \in [Tiers -> Nat]
    /\ oversub  \in [Tiers -> Nat]
    /\ downlink \in [Tiers -> Nat]
    /\ uplink   \in [Tiers -> Nat]
    /\ count    \in [Tiers -> Nat]
    /\ demand   \in [Tiers -> Nat]
    /\ endpoints \in Nat
    /\ nics      \in Nat
    /\ rejected  \in BOOLEAN
    /\ done      \in BOOLEAN

-----------------------------------------------------------------------------
(*                         UNIVERSAL INVARIANTS                              *)
(* These hold for ALL input combinations, including rejected ones.           *)
-----------------------------------------------------------------------------

(* 1. Port conservation: downlink + uplink = ports for every tier.           *)
PortConservation ==
    \A t \in Tiers : downlink[t] + uplink[t] = ports[t]

(* 2. Top tier shape: all ports face downward, no uplinks.                   *)
TopTierShape ==
    /\ uplink[NumTiers]   = 0
    /\ downlink[NumTiers] = ports[NumTiers]

(* 3. Non-zero ports: when not rejected, every tier has at least 1 downlink  *)
(*    and every non-top tier has at least 1 uplink.                          *)
NonZeroPorts ==
    ~rejected =>
        /\ \A t \in Tiers : downlink[t] >= 1
        /\ \A t \in Tiers : t /= NumTiers => uplink[t] >= 1

-----------------------------------------------------------------------------
(*                      INTENT-DEPENDENT INVARIANTS                          *)
(* These hold when the configuration is accepted (~rejected).                *)
-----------------------------------------------------------------------------

(* 4. Oversubscription honored: the port split matches the formula exactly.  *)
(*    downlink[t] = floor(ports[t] * oversub[t] / (oversub[t] + 100))       *)
(*    for non-top tiers.                                                     *)
OversubHonored ==
    ~rejected =>
        \A t \in Tiers :
            t /= NumTiers =>
                downlink[t] = (ports[t] * oversub[t]) \div (oversub[t] + 100)

(* 5. Endpoint capacity: the bottom tier can serve all endpoint NICs.        *)
(*    count[1] * downlink[1] >= endpoints * nics                            *)
EndpointCapacity ==
    ~rejected =>
        count[1] * downlink[1] >= endpoints * nics

(* 6. Cascading capacity: each tier can absorb all uplinks from below.       *)
(*    count[i] * downlink[i] >= count[i-1] * uplink[i-1]  for i > 1        *)
CascadingCapacity ==
    ~rejected =>
        \A t \in Tiers :
            t > 1 =>
                count[t] * downlink[t] >= count[t - 1] * uplink[t - 1]

(* 7a. Capacity lower bound (universal): every accepted tier count serves   *)
(*     its incoming demand.  This is the only count theorem that applies to  *)
(*     every production solution: placement rack multiples, minimum          *)
(*     switches per scope, balanced or isolated plane ownership, authored    *)
(*     fixed/stepped count lattices and soft preferences may all raise a     *)
(*     production count strictly above Ceil(demand, downlink).               *)
CapacityLowerBound ==
    ~rejected =>
        \A t \in Tiers :
            /\ downlink[t] > 0
            /\ count[t] * downlink[t] >= demand[t]
            /\ count[t] >= Ceil(demand[t], downlink[t])

(* Applicability predicate of the arithmetic-ceiling theorem (RT-ARCH-077).  *)
(* This module's entire state space is unconstrained Auto CLOS: it models no *)
(* count lattice, placement, physical isolation, topology family, or         *)
(* preference obligation, so the predicate is TRUE for every modeled state.  *)
(* Production solving is scoped by TierSelection.tla, which models those     *)
(* obligations and proves that only this predicate makes the ceiling exact.  *)
UnconstrainedAutoClos == TRUE

(* 7b. Conditional minimality: in unconstrained Auto CLOS, count[i] is the   *)
(*     smallest integer satisfying the capacity constraint:                  *)
(*       count[i] = Ceil(demand[i], downlink[i])                            *)
(*       (count[i] - 1) * downlink[i] < demand[i]                           *)
(*     This is NOT a production-wide optimality claim.                       *)
UnconstrainedCountMinimal ==
    (~rejected /\ UnconstrainedAutoClos) =>
        \A t \in Tiers :
            /\ downlink[t] > 0
            /\ count[t] = Ceil(demand[t], downlink[t])
            /\ (count[t] > 0) => ((count[t] - 1) * downlink[t] < demand[t])

(* 8. Demand chain: demand propagates correctly bottom-up.                   *)
(*    demand[1] = endpoints * nics                                          *)
(*    demand[i] = count[i-1] * uplink[i-1]  for i > 1                      *)
DemandChain ==
    ~rejected =>
        /\ demand[1] = endpoints * nics
        /\ \A t \in Tiers :
            t > 1 => demand[t] = count[t - 1] * uplink[t - 1]

-----------------------------------------------------------------------------
(*                       REJECTION INVARIANTS                                *)
-----------------------------------------------------------------------------

(* Input feasibility must not depend on computed downlink/uplink values:   *)
(* a broken splitter must not justify rejecting an otherwise valid input. *)
(* For positive ports and natural oversub, downlink < ports automatically; *)
(* downlink >= 1 iff ports * oversub >= oversub + 100.                     *)
InputFeasible ==
    /\ \A t \in Tiers : ports[t] >= 2
    /\ \A t \in Tiers : t /= NumTiers =>
        ports[t] * oversub[t] >= oversub[t] + 100

(* 9. Rejection justified by the authored input, independently of output. *)
RejectionJustified ==
    rejected => ~InputFeasible

(* 10. Acceptance sound: if not rejected, all basic constraints hold.        *)
AcceptanceSound ==
    ~rejected =>
        /\ InputFeasible
        /\ \A t \in Tiers : downlink[t] >= 1
        /\ \A t \in Tiers : t /= NumTiers => uplink[t] >= 1

(* 11. Rejection occurs: for negative testing configs (e.g. ports=1),        *)
(*     every reachable state must be rejected.  Only enable this invariant  *)
(*     in .cfg files designed for negative testing.                          *)
RejectionOccurs ==
    done => rejected

=============================================================================
