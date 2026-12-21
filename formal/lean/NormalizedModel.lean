import Std

namespace CompuTwin.NormalizedModel

/-- A row of `physical_term(id, base, placements)`, indexed by its contiguous `id : Nat`. -/
structure TermRow where
  base : Option Nat
  placements : Nat
  deriving DecidableEq, Inhabited, Repr

/-- A row of `context_edge(parent, parent_context, child, first, until, context)`. -/
structure CtxEdge where
  parent : Nat
  parentCtx : Nat
  child : Nat
  first : Nat
  stop : Nat
  childCtx : Nat
  deriving DecidableEq, Inhabited, Repr

/-- A row of `variant(base, context, term)`. -/
structure VariantRow where
  base : Nat
  context : Nat
  term : Nat
  deriving DecidableEq, Inhabited, Repr

/-- A row of `fact_override(term, context, collection, key, pointer)` with interned `factKey`. -/
structure OverrideRow where
  term : Nat
  context : Nat
  factKey : Nat
  deriving DecidableEq, Inhabited, Repr

/-- Extracted integer tables of a `computwin.physical-snapshot.v1` normalized model. -/
structure Snapshot where
  root : Nat
  terms : List TermRow
  cells : List (List Nat)
  rank : List Nat
  contexts : List (List Nat)
  edges : List CtxEdge
  variants : List VariantRow
  overrides : List OverrideRow
  deriving DecidableEq, Inhabited, Repr

def sumNat : List Nat → Nat
  | [] => 0
  | x :: xs => x + sumNat xs

def countEq (target : Nat) : List Nat → Nat
  | [] => 0
  | x :: xs => (if x == target then 1 else 0) + countEq target xs

def isBase (m : Snapshot) (t : Nat) : Bool :=
  match m.terms[t]? with
  | some r => r.base.isNone
  | none => false

def baseOf (m : Snapshot) (t : Nat) : Option Nat :=
  match m.terms[t]? with
  | some r => some (r.base.getD t)
  | none => none

def cellsOf (m : Snapshot) (p : Nat) : List Nat :=
  (m.cells[p]?).getD []

def contextsOf (m : Snapshot) (t : Nat) : List Nat :=
  (m.contexts[t]?).getD []

def rankOf (m : Snapshot) (t : Nat) : Nat :=
  (m.rank[t]?).getD 0

def cellMultiplicity (m : Snapshot) (p c : Nat) : Nat :=
  countEq c (cellsOf m p)

/-- Total placements of base definition `d`, summing group 0 (`d`) and all variant terms of `d`. -/
def defPlacements (m : Snapshot) (d : Nat) : Nat :=
  sumNat ((List.range m.terms.length).map fun t =>
    match m.terms[t]? with
    | some r => if r.base.getD t == d then r.placements else 0
    | none => 0)

/-- Total placements induced on child definition `d` by all parent base definitions. -/
def incomingPlacements (m : Snapshot) (d : Nat) : Nat :=
  sumNat ((List.range m.terms.length).map fun p =>
    if isBase m p then defPlacements m p * cellMultiplicity m p d else 0)

/-- Non-empty transitive containment in the definition `cell` graph. -/
inductive CellReach (m : Snapshot) : Nat → Nat → Prop
  | step {p c} : c ∈ cellsOf m p → CellReach m p c
  | trans {a b c} : CellReach m a b → CellReach m b c → CellReach m a c

def hasContexts (m : Snapshot) : Bool :=
  m.contexts.any (fun cs => !cs.isEmpty)
    || !m.edges.isEmpty
    || !m.variants.isEmpty
    || !m.overrides.isEmpty

def childHasEdges (m : Snapshot) (c : Nat) : Bool :=
  m.edges.any (fun e => e.child == c) || !(contextsOf m c).isEmpty

def effectiveTerm (m : Snapshot) (b ctx : Nat) : Nat :=
  match m.variants.find? (fun v => v.base == b && v.context == ctx) with
  | some v => v.term
  | none => b

def inducedContextWeight (m : Snapshot) (d ctx : Nat) : Nat :=
  if d == m.root && ctx == 0 then 1
  else
    sumNat (m.edges.map fun e =>
      if e.child == d && e.childCtx == ctx then
        ((contextsOf m e.parent)[e.parentCtx]?.getD 0) * (e.stop - e.first)
      else 0)

def termInducedPlacements (m : Snapshot) (t : Nat) : Nat :=
  match baseOf m t with
  | none => 0
  | some b =>
    sumNat ((List.range (contextsOf m b).length).map fun ctx =>
      if effectiveTerm m b ctx == t then inducedContextWeight m b ctx else 0)

def locateContextAux : List Nat → Nat → Nat → Option Nat
  | [], _, _ => none
  | w :: ws, idx, rem =>
    if rem < w then some idx else locateContextAux ws (idx + 1) (rem - w)

def locateContext (m : Snapshot) (b ord : Nat) : Option Nat :=
  locateContextAux (contextsOf m b) 0 ord

/-- Law 1: Unique root, strict DAG acyclicity, and definition multiplicity conservation. -/
def checkMultiplicity (m : Snapshot) : Bool :=
  (m.cells.length == m.terms.length)
  && (m.rank.length == m.terms.length)
  && (m.contexts.length == m.terms.length)
  && isBase m m.root
  && (defPlacements m m.root == 1)
  && (List.range m.terms.length).all (fun p => cellMultiplicity m p m.root == 0)
  && (List.range m.terms.length).all (fun t =>
      match m.terms[t]? with
      | none => false
      | some r =>
        match r.base with
        | some b => isBase m b && (cellsOf m t).isEmpty
        | none => (cellsOf m t).all (fun c => isBase m c && decide (rankOf m t < rankOf m c)))
  && (List.range m.terms.length).all (fun d =>
      !isBase m d || (d == m.root) || (defPlacements m d == incomingPlacements m d))

def checkEdgeWellFormed (m : Snapshot) (e : CtxEdge) : Bool :=
  isBase m e.parent
  && decide (e.parentCtx < (contextsOf m e.parent).length)
  && isBase m e.child
  && decide (e.childCtx < (contextsOf m e.child).length)
  && decide (e.first < e.stop)
  && decide (e.stop ≤ (cellsOf m e.parent).length)
  && (List.range (e.stop - e.first)).all (fun k =>
      (cellsOf m e.parent)[e.first + k]? == some e.child)

def edgesDisjointAt (m : Snapshot) (i j : Nat) : Bool :=
  if i == j then true
  else
    match m.edges[i]?, m.edges[j]? with
    | some ei, some ej =>
      if ei.parent == ej.parent && ei.parentCtx == ej.parentCtx then
        decide (ei.stop ≤ ej.first ∨ ej.stop ≤ ei.first)
      else true
    | _, _ => true

def cellCovered (m : Snapshot) (p pctx cIdx : Nat) : Bool :=
  match (cellsOf m p)[cIdx]? with
  | none => false
  | some c =>
    if !childHasEdges m c then true
    else
      m.edges.any (fun e =>
        e.parent == p && e.parentCtx == pctx && e.child == c
        && decide (e.first ≤ cIdx) && decide (cIdx < e.stop))

/-- Law 2: Non-empty pairwise-disjoint total context partitions and strict weight conservation. -/
def checkContexts (m : Snapshot) : Bool :=
  if !hasContexts m then
    m.edges.isEmpty && m.variants.isEmpty && m.overrides.isEmpty
    && (List.range m.terms.length).all (fun t => isBase m t)
  else
    (contextsOf m m.root == [1])
    && m.edges.all (fun e => e.child != m.root)
    && (List.range m.terms.length).all (fun t => isBase m t || (contextsOf m t).isEmpty)
    && m.edges.all (checkEdgeWellFormed m)
    && (List.range m.edges.length).all (fun i =>
        (List.range m.edges.length).all (fun j => edgesDisjointAt m i j))
    && (List.range m.terms.length).all (fun p =>
        !isBase m p ||
        (List.range (contextsOf m p).length).all (fun pctx =>
          (List.range (cellsOf m p).length).all (fun cIdx => cellCovered m p pctx cIdx)))
    && (List.range m.terms.length).all (fun d =>
        !isBase m d ||
        ((List.range (contextsOf m d).length).all (fun ctx =>
          inducedContextWeight m d ctx == ((contextsOf m d)[ctx]?.getD 0))
         && (sumNat ((List.range (contextsOf m d).length).map (inducedContextWeight m d))
              == defPlacements m d)
         && (sumNat (contextsOf m d) == defPlacements m d)))
    && (List.range m.terms.length).all (fun t =>
        match m.terms[t]? with
        | some r => termInducedPlacements m t == r.placements
        | none => false)

def checkVariantRow (m : Snapshot) (v : VariantRow) : Bool :=
  isBase m v.base
  && decide (v.context < (contextsOf m v.base).length)
  && match m.terms[v.term]? with
     | some r => r.base == some v.base
     | none => false

def variantsUniqueAt (m : Snapshot) (i j : Nat) : Bool :=
  if i == j then true
  else
    match m.variants[i]?, m.variants[j]? with
    | some vi, some vj => !(vi.base == vj.base && vi.context == vj.context)
    | _, _ => true

def checkOverrideRow (m : Snapshot) (o : OverrideRow) : Bool :=
  match baseOf m o.term with
  | none => false
  | some b =>
    isBase m b
    && decide (o.context < (contextsOf m b).length)
    && (effectiveTerm m b o.context == o.term)

def overridesUniqueAt (m : Snapshot) (i j : Nat) : Bool :=
  if i == j then true
  else
    match m.overrides[i]?, m.overrides[j]? with
    | some oi, some oj =>
      !(baseOf m oi.term == baseOf m oj.term
        && oi.context == oj.context
        && oi.factKey == oj.factKey)
    | _, _ => true

/-- Law 3: Valid variants, total ordinal-to-context projection, and deterministic overrides. -/
def checkVariantsAndOverrides (m : Snapshot) : Bool :=
  m.variants.all (checkVariantRow m)
  && (List.range m.variants.length).all (fun i =>
      (List.range m.variants.length).all (fun j => variantsUniqueAt m i j))
  && (List.range m.terms.length).all (fun t =>
      isBase m t || m.variants.any (fun v => v.term == t))
  && m.overrides.all (checkOverrideRow m)
  && (List.range m.overrides.length).all (fun i =>
      (List.range m.overrides.length).all (fun j => overridesUniqueAt m i j))

def checkModel (m : Snapshot) : Bool :=
  checkMultiplicity m && checkContexts m && checkVariantsAndOverrides m

private theorem isBase_lt {m : Snapshot} {t : Nat} (h : isBase m t = true) : t < m.terms.length := by
  unfold isBase at h
  split at h
  · next r hr =>
    obtain ⟨hlt, _⟩ := List.getElem?_eq_some_iff.mp hr
    exact hlt
  · contradiction

private theorem reach_rank_lt {m : Snapshot}
    (hstep : ∀ t < m.terms.length, isBase m t = true →
      ∀ c ∈ cellsOf m t, isBase m c = true ∧ rankOf m t < rankOf m c)
    {a b : Nat} (ha : isBase m a = true) (hr : CellReach m a b) :
    isBase m b = true ∧ rankOf m a < rankOf m b := by
  induction hr with
  | @step p c hmem =>
    exact hstep p (isBase_lt ha) ha c hmem
  | trans _ _ ih1 ih2 =>
    obtain ⟨hb, hlt1⟩ := ih1 ha
    obtain ⟨hc, hlt2⟩ := ih2 hb
    exact ⟨hc, Nat.lt_trans hlt1 hlt2⟩

theorem locateContextAux_total (weights : List Nat) (idx ord : Nat)
    (h : ord < sumNat weights) :
    ∃ ctx, locateContextAux weights idx ord = some ctx ∧ ctx < idx + weights.length := by
  induction weights generalizing idx ord with
  | nil => simp [sumNat] at h
  | cons w ws ih =>
    simp only [locateContextAux]
    split
    · exact ⟨idx, rfl, by simp⟩
    · next hge =>
      have hrem : ord - w < sumNat ws := by simp [sumNat] at h; omega
      obtain ⟨ctx, hfound, hlt⟩ := ih (idx + 1) (ord - w) hrem
      exact ⟨ctx, hfound, by simp at hlt ⊢; omega⟩

/-- Kernel-certified structural conservation laws for a normalized `model.sqlite` snapshot. -/
structure ConservationCertificate (m : Snapshot) : Prop where
  rootIsBase : isBase m m.root = true
  rootPlacements : defPlacements m m.root = 1
  rootNoParents : ∀ p < m.terms.length, cellMultiplicity m p m.root = 0
  multiplicityConserved :
    ∀ d < m.terms.length, isBase m d = true → d ≠ m.root →
      defPlacements m d = incomingPlacements m d
  uniquePlacedRoot :
    ∀ d < m.terms.length, isBase m d = true → defPlacements m d > 0 →
      incomingPlacements m d = 0 → d = m.root
  acyclic : ∀ d < m.terms.length, isBase m d = true → ¬ CellReach m d d
  edgesNonEmpty : hasContexts m = true → ∀ e ∈ m.edges, e.first < e.stop
  edgesDisjoint :
    hasContexts m = true →
    ∀ i < m.edges.length, ∀ j < m.edges.length, i ≠ j →
      ∀ ei ej, m.edges[i]? = some ei → m.edges[j]? = some ej →
      ei.parent = ej.parent → ei.parentCtx = ej.parentCtx →
      ei.stop ≤ ej.first ∨ ej.stop ≤ ei.first
  cellsPartitioned :
    hasContexts m = true →
    ∀ p < m.terms.length, isBase m p = true →
      ∀ pctx < (contextsOf m p).length, ∀ cIdx < (cellsOf m p).length,
      ∀ c, (cellsOf m p)[cIdx]? = some c → childHasEdges m c = true →
      ∃ e ∈ m.edges, e.parent = p ∧ e.parentCtx = pctx ∧ e.child = c ∧ e.first ≤ cIdx ∧ cIdx < e.stop
  weightsConserved :
    hasContexts m = true →
    ∀ t < m.terms.length, ∀ r, m.terms[t]? = some r → termInducedPlacements m t = r.placements
  variantsValid :
    ∀ v ∈ m.variants, isBase m v.base = true ∧ v.context < (contextsOf m v.base).length
  projectionTotal :
    hasContexts m = true →
    ∀ b < m.terms.length, isBase m b = true → ∀ ord < defPlacements m b,
      ∃ ctx < (contextsOf m b).length, locateContext m b ord = some ctx
  overridesDeterministic :
    ∀ i < m.overrides.length, ∀ j < m.overrides.length, i ≠ j →
      ∀ oi oj, m.overrides[i]? = some oi → m.overrides[j]? = some oj →
      ¬ (baseOf m oi.term = baseOf m oj.term ∧ oi.context = oj.context ∧ oi.factKey = oj.factKey)

theorem conserved (m : Snapshot) (ok : checkModel m = true) : ConservationCertificate m := by
  simp only [checkModel, Bool.and_eq_true] at ok
  obtain ⟨⟨hmult, hctx⟩, hvo⟩ := ok
  simp only [checkMultiplicity, Bool.and_eq_true] at hmult
  obtain ⟨⟨⟨⟨⟨⟨⟨_, _⟩, _⟩, hrootBase⟩, hrootPl⟩, hrootNoPar⟩, hdag⟩, hcons⟩ := hmult
  have hrootPl' : defPlacements m m.root = 1 := by simpa using hrootPl
  have hrootNoPar' : ∀ p < m.terms.length, cellMultiplicity m p m.root = 0 := by
    intro p hp
    have h := List.all_eq_true.mp hrootNoPar p (List.mem_range.mpr hp)
    simpa using h
  have hcons' : ∀ d < m.terms.length, isBase m d = true → d ≠ m.root →
      defPlacements m d = incomingPlacements m d := by
    intro d hd hbase hne
    have h := List.all_eq_true.mp hcons d (List.mem_range.mpr hd)
    simp only [Bool.or_eq_true, Bool.not_eq_true', beq_iff_eq] at h
    rcases h with ⟨h1 | h2⟩ | h3
    · rw [hbase] at h1; contradiction
    · exact False.elim (hne h2)
    · exact h3
  have hunique : ∀ d < m.terms.length, isBase m d = true → defPlacements m d > 0 →
      incomingPlacements m d = 0 → d = m.root := by
    intro d hd hbase hpos hzero
    by_cases hne : d = m.root
    · exact hne
    · have heq := hcons' d hd hbase hne
      omega
  have hstep : ∀ t < m.terms.length, isBase m t = true →
      ∀ c ∈ cellsOf m t, isBase m c = true ∧ rankOf m t < rankOf m c := by
    intro t ht hbase c hc
    have htcheck := List.all_eq_true.mp hdag t (List.mem_range.mpr ht)
    unfold isBase at hbase
    cases hterm : m.terms[t]? with
    | none => simp [hterm] at hbase
    | some r =>
      simp only [hterm] at hbase htcheck
      cases hrb : r.base with
      | some _ => simp [hrb] at hbase
      | none =>
        simp only [hrb] at htcheck
        have hcc := List.all_eq_true.mp htcheck c hc
        simp only [Bool.and_eq_true, decide_eq_true_eq] at hcc
        exact hcc
  have hacyc : ∀ d < m.terms.length, isBase m d = true → ¬ CellReach m d d := by
    intro d _ hbase hloop
    have ⟨_, hlt⟩ := reach_rank_lt hstep hbase hloop
    exact Nat.lt_irrefl _ hlt
  simp only [checkVariantsAndOverrides, Bool.and_eq_true] at hvo
  obtain ⟨⟨⟨⟨hvarRows, _⟩, _⟩, _⟩, hovUniq⟩ := hvo
  have hvarValid : ∀ v ∈ m.variants, isBase m v.base = true ∧ v.context < (contextsOf m v.base).length := by
    intro v hv
    have h := List.all_eq_true.mp hvarRows v hv
    simp only [checkVariantRow, Bool.and_eq_true, decide_eq_true_eq] at h
    exact h.1
  have hovDet : ∀ i < m.overrides.length, ∀ j < m.overrides.length, i ≠ j →
      ∀ oi oj, m.overrides[i]? = some oi → m.overrides[j]? = some oj →
      ¬ (baseOf m oi.term = baseOf m oj.term ∧ oi.context = oj.context ∧ oi.factKey = oj.factKey) := by
    intro i hi j hj hne oi oj hoi hoj hdup
    have h1 := List.all_eq_true.mp hovUniq i (List.mem_range.mpr hi)
    have h2 := List.all_eq_true.mp h1 j (List.mem_range.mpr hj)
    simp only [overridesUniqueAt, hne, ↓reduceIte, hoi, hoj] at h2
    obtain ⟨hb, hc, hf⟩ := hdup
    simp [hb, hc, hf] at h2
    exact hne h2
  refine {
    rootIsBase := hrootBase
    rootPlacements := hrootPl'
    rootNoParents := hrootNoPar'
    multiplicityConserved := hcons'
    uniquePlacedRoot := hunique
    acyclic := hacyc
    edgesNonEmpty := ?_
    edgesDisjoint := ?_
    cellsPartitioned := ?_
    weightsConserved := ?_
    variantsValid := hvarValid
    projectionTotal := ?_
    overridesDeterministic := hovDet
  }
  · intro hhas e he
    simp only [checkContexts, hhas, Bool.not_true, Bool.false_eq_true, ↓reduceIte, Bool.and_eq_true] at hctx
    have hedges := hctx.1.1.1.1.2
    have h := List.all_eq_true.mp hedges e he
    simp only [checkEdgeWellFormed, Bool.and_eq_true, decide_eq_true_eq] at h
    exact h.1.1.2
  · intro hhas i hi j hj hne ei ej hei hej hp hpc
    simp only [checkContexts, hhas, Bool.not_true, Bool.false_eq_true, ↓reduceIte, Bool.and_eq_true] at hctx
    obtain ⟨⟨⟨⟨_, hdisj⟩, _⟩, _⟩, _⟩ := hctx
    have h1 := List.all_eq_true.mp hdisj i (List.mem_range.mpr hi)
    have h2 := List.all_eq_true.mp h1 j (List.mem_range.mpr hj)
    have hij : (i == j) = false := beq_false_of_ne hne
    simp only [edgesDisjointAt, hij, Bool.false_eq_true, ↓reduceIte, hei, hej, hp, hpc,
      beq_self_eq_true, Bool.and_self, decide_eq_true_eq] at h2
    exact h2
  · intro hhas p hp hbase pctx hpctx cIdx hcIdx c hcell hce
    simp only [checkContexts, hhas, Bool.not_true, Bool.false_eq_true, ↓reduceIte, Bool.and_eq_true] at hctx
    obtain ⟨⟨⟨_, hcov⟩, _⟩, _⟩ := hctx
    have h1 := List.all_eq_true.mp hcov p (List.mem_range.mpr hp)
    simp only [hbase, Bool.not_true, Bool.false_or] at h1
    have h2 := List.all_eq_true.mp h1 pctx (List.mem_range.mpr hpctx)
    have h3 := List.all_eq_true.mp h2 cIdx (List.mem_range.mpr hcIdx)
    simp only [cellCovered, hcell, hce, Bool.not_true, Bool.false_eq_true, ↓reduceIte, List.any_eq_true,
      Bool.and_eq_true, beq_iff_eq, decide_eq_true_eq] at h3
    obtain ⟨e, he, ⟨⟨⟨⟨hep, hepc⟩, hec⟩, hle⟩, hlt⟩⟩ := h3
    exact ⟨e, he, hep, hepc, hec, hle, hlt⟩
  · intro hhas t ht r hr
    simp only [checkContexts, hhas, Bool.not_true, Bool.false_eq_true, ↓reduceIte, Bool.and_eq_true] at hctx
    obtain ⟨_, htermW⟩ := hctx
    have h := List.all_eq_true.mp htermW t (List.mem_range.mpr ht)
    simpa [hr] using h
  · intro hhas b hb hbase ord hord
    simp only [checkContexts, hhas, Bool.not_true, Bool.false_eq_true, ↓reduceIte, Bool.and_eq_true] at hctx
    obtain ⟨⟨_, hdW⟩, _⟩ := hctx
    have h1 := List.all_eq_true.mp hdW b (List.mem_range.mpr hb)
    simp only [hbase, Bool.not_true, Bool.false_or, Bool.and_eq_true, beq_iff_eq] at h1
    have hsum : sumNat (contextsOf m b) = defPlacements m b := h1.2
    obtain ⟨ctx, hloc, hlt⟩ := locateContextAux_total (contextsOf m b) 0 ord (by omega)
    exact ⟨ctx, by simpa using hlt, hloc⟩

end CompuTwin.NormalizedModel
