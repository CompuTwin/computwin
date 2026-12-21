import Std

namespace CompuTwin

/-- One permitted bidirectional forwarding step, or a lane across physical cable segments. -/
inductive Medium where
  | forwarding
  | cable (segments : List Nat)
  deriving DecidableEq, Inhabited, Repr

structure Edge where
  a : Nat
  b : Nat
  medium : Medium
  deriving DecidableEq, Inhabited, Repr

def Edge.joins (e : Edge) (u v : Nat) : Prop :=
  (e.a = u ∧ e.b = v) ∨ (e.a = v ∧ e.b = u)
instance (e : Edge) (u v : Nat) : Decidable (e.joins u v) := by unfold Edge.joins; infer_instance

def Live (down : List Nat) : Medium → Prop
  | .forwarding => True
  | .cable cs => ∀ c ∈ cs, c ∉ down

inductive Reach (edges : Array Edge) (down : List Nat) : Nat → Nat → Prop
  | refl (u) : Reach edges down u u
  | step {u v w e} : e ∈ edges → e.joins u v → Live down e.medium →
      Reach edges down v w → Reach edges down u w

theorem trans {g d a b c} (p : Reach g d a b) (q : Reach g d b c) : Reach g d a c := by
  induction p with
  | refl => exact q
  | step m j s _ ih => exact .step m j s (ih q)

theorem back {g d a b} (p : Reach g d a b) : Reach g d b a := by
  induction p with
  | refl => exact .refl _
  | step m j s _ ih => exact trans ih (.step m j.symm s (.refl _))

abbrev Route := List (Nat × Nat)

def Colored (color : Nat → Nat) (k : Nat) : Medium → Bool
  | .forwarding => true
  | .cable cs => !cs.isEmpty && cs.all (fun c => color c == k)

def checkRoute (g : Array Edge) (color : Nat → Nat) (k goal : Nat) : Nat → Route → Bool
  | u, [] => u == goal
  | u, (i,v)::rest => match g[i]? with
    | none => false
    | some e => decide (e.joins u v) && Colored color k e.medium && checkRoute g color k goal v rest

theorem routeSound {g color k goal down} (safe : ∀ i ∈ down, color i ≠ k)
    (u : Nat) (r : Route) : checkRoute g color k goal u r = true → Reach g down u goal := by
  induction r generalizing u with
  | nil =>
    intro h
    have : u = goal := by simpa [checkRoute] using h
    subst goal; exact .refl _
  | cons e r ih =>
    obtain ⟨i,v⟩ := e
    intro h
    simp only [checkRoute] at h
    split at h
    · contradiction
    next edge hidx =>
      simp only [Bool.and_eq_true, decide_eq_true_eq] at h
      apply Reach.step (Array.mem_of_getElem? hidx) h.1.1 _ (ih _ h.2)
      cases m : edge.medium with
      | forwarding => trivial
      | cable cs =>
        have hcol := h.1.2
        simp only [m, Colored, Bool.and_eq_true] at hcol
        intro c hc hd
        have hck : color c = k := by
          have := List.all_eq_true.mp hcol.2 c hc
          simpa using this
        exact safe c hd hck

private theorem spare (blocked available : List Nat) (nd : available.Nodup)
    (size : blocked.length < available.length) : ∃ k ∈ available, k ∉ blocked := by
  induction blocked generalizing available with
  | nil =>
    cases available with
    | nil => simp at size
    | cons k rest => exact ⟨k, by simp, by simp⟩
  | cons b rest ih =>
    have lower := List.le_length_erase (a := b) (l := available)
    have enough : rest.length < (available.erase b).length := by simp at size; omega
    obtain ⟨k, h, free⟩ := ih (available.erase b) (nd.erase b) enough
    have both := nd.mem_erase_iff.mp h
    exact ⟨k, both.2, by simpa using And.intro both.1 free⟩

/-- All distinct terminals in the named domain have k+1 physically cable-disjoint
routes to the common root. Failing any list of at most k physical cables leaves
every pair connected, including endpoints whose surviving routes use different colors. -/
theorem certified (g : Array Edge) (members : Fin n → Nat) (root budget : Nat)
    (color : Fin n → Nat → Nat) (route : Fin n → Fin (budget+1) → Route)
    (checked : ∀ v k, checkRoute g (color v) k.val root (members v) (route v k) = true)
    (down : List Nat) (limit : down.length ≤ budget) (a b : Fin n) :
    Reach g down (members a) (members b) := by
  have toRoot (v : Fin n) : Reach g down (members v) root := by
    obtain ⟨k,h,free⟩ := spare (down.map (color v)) (List.range (budget+1)) List.nodup_range (by simp; omega)
    let i : Fin (budget+1) := ⟨k,List.mem_range.mp h⟩
    exact routeSound (k := k) (fun c hc eq => free (eq ▸ List.mem_map_of_mem hc)) _ _ (checked v i)
  exact trans (toRoot a) (back (toRoot b))

/-- When every live edge stays on one side, terminals on opposite sides are disconnected. -/
theorem separated (g : Array Edge) (down : List Nat) (side : Nat → Bool) (a b : Nat)
    (closed : ∀ e ∈ g, Live down e.medium → side e.a = side e.b)
    (opposite : side a ≠ side b) : ¬ Reach g down a b := by
  intro p
  apply opposite
  clear opposite
  induction p with
  | refl => rfl
  | step m joins live _ ih =>
    have h := closed _ m live
    rcases joins with ⟨rfl,rfl⟩ | ⟨rfl,rfl⟩
    · exact h.trans ih
    · exact h.symm.trans ih

def cutEdge (side : Nat → Bool) (down : List Nat) (e : Edge) : Bool :=
  (side e.a == side e.b) || match e.medium with
    | .forwarding => false
    | .cable cs => cs.any down.contains

theorem cutSound (g : Array Edge) (down : List Nat) (side : Nat → Bool) (a b : Nat)
    (checked : g.all (cutEdge side down) = true) (apart : side a ≠ side b) :
    ¬ Reach g down a b := by
  apply separated g down side a b _ apart
  intro e hm live
  have h := (Array.all_eq_true_iff_forall_mem.mp checked) e hm
  simp only [cutEdge, Bool.or_eq_true, beq_iff_eq] at h
  rcases h with h | h
  · exact h
  · cases m : e.medium with
    | forwarding => simp [m] at h
    | cable cs =>
      simp only [m, List.any_eq_true] at h
      obtain ⟨c, hc, hdown⟩ := h
      have hmem : c ∈ down := by simpa using hdown
      have hlive : ∀ x ∈ cs, x ∉ down := by simpa [Live, m] using live
      exact False.elim (hlive c hc hmem)

end CompuTwin
