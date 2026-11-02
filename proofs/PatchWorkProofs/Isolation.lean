import PatchWorkProofs.SystemGraph

/-!
# Isolation — islands and their boundary (ADR 0005, design `isolated-verification.md` §8)

An **island** is a set of Systems closed under containment (`parent`). Every crossing (one
direction of a Stitch: provider = owner, consumer = caller; ADR 0013) is classified as
**inbound** (entry point), **outbound** (dependency), **internal** or **external**.

`pw_isolate::classify` is the executable mirror of `classify`; the Rust island closure mirrors
`inIsland`.
-/

namespace PatchWork.Isolation

open PatchWork

inductive Side where
  | inbound
  | outbound
  | internal
  | external
  deriving DecidableEq, Repr

/-- Classification from where the provider and consumer ends lie. -/
def classify (providerIn consumerIn : Bool) : Side :=
  match providerIn, consumerIn with
  | true, false => .inbound
  | false, true => .outbound
  | true, true => .internal
  | false, false => .external

/-- The side of Stitch `s` for the island given by the membership test `inI`. -/
def side (inI : SystemId → Bool) (s : Crossing) : Side :=
  classify (inI s.owner) (inI s.caller)

/-! ## Contract `isolate.boundary-partition` -/

theorem side_inbound_iff (inI : SystemId → Bool) (s : Crossing) :
    side inI s = .inbound ↔ inI s.owner = true ∧ inI s.caller = false := by
  unfold side classify
  cases inI s.owner <;> cases inI s.caller <;> simp

theorem side_outbound_iff (inI : SystemId → Bool) (s : Crossing) :
    side inI s = .outbound ↔ inI s.owner = false ∧ inI s.caller = true := by
  unfold side classify
  cases inI s.owner <;> cases inI s.caller <;> simp

theorem side_internal_iff (inI : SystemId → Bool) (s : Crossing) :
    side inI s = .internal ↔ inI s.owner = true ∧ inI s.caller = true := by
  unfold side classify
  cases inI s.owner <;> cases inI s.caller <;> simp

theorem side_external_iff (inI : SystemId → Bool) (s : Crossing) :
    side inI s = .external ↔ inI s.owner = false ∧ inI s.caller = false := by
  unfold side classify
  cases inI s.owner <;> cases inI s.caller <;> simp

/-- Exhaustive: every Stitch is in one of the four classes. Exclusivity is constructor
    distinctness of `Side` (`side` is a function). -/
theorem side_exhaustive (inI : SystemId → Bool) (s : Crossing) :
    side inI s = .inbound ∨ side inI s = .outbound ∨ side inI s = .internal ∨
      side inI s = .external := by
  cases side inI s <;> simp

/-- Exactly the boundary Stitches cross: inbound or outbound ↔ the ends disagree. -/
theorem crosses_iff (inI : SystemId → Bool) (s : Crossing) :
    (side inI s = .inbound ∨ side inI s = .outbound) ↔ inI s.owner ≠ inI s.caller := by
  unfold side classify
  cases inI s.owner <;> cases inI s.caller <;> simp

/-! ## Duality: the island's entry points are the rest of the world's dependencies -/

def Side.flip : Side → Side
  | .inbound => .outbound
  | .outbound => .inbound
  | .internal => .external
  | .external => .internal

theorem side_complement (inI : SystemId → Bool) (s : Crossing) :
    side (fun x => !inI x) s = (side inI s).flip := by
  unfold side classify
  cases h1 : inI s.owner <;> cases h2 : inI s.caller <;> simp [h1, h2, Side.flip]

/-! ## Island closure under containment

`inIsland g sel n x`: `x` is selected, or an ancestor within `n` `parent` steps is. The fuel
bounds the walk exactly as the Rust closure bounds it by the number of blocks. -/

def inIsland (g : SystemGraph) (sel : SystemId → Bool) : Nat → SystemId → Bool
  | 0, x => sel x
  | n + 1, x =>
    sel x ||
      match g.parent x with
      | some p => inIsland g sel n p
      | none => false

theorem selected_in_island (g : SystemGraph) (sel : SystemId → Bool) (n : Nat) (x : SystemId)
    (h : sel x = true) : inIsland g sel n x = true := by
  cases n <;> simp [inIsland, h]

/-- An orphan (no owner) enters an island only if it is selected: placement under another System
brings it in nowhere. The Rust closure (`pw_isolate::island`) matches this over Systems: it
follows ownership, never a forward link to a crossing end nobody owns, and reports such an orphan
(`island.owner-missing`). -/
theorem orphan_not_in_island (g : SystemGraph) (sel : SystemId → Bool) (n : Nat) (x : SystemId)
    (hp : g.parent x = none) (hs : sel x = false) : inIsland g sel n x = false := by
  cases n <;> simp [inIsland, hp, hs]

/-- More fuel never removes a member. -/
theorem island_mono_fuel (g : SystemGraph) (sel : SystemId → Bool) :
    ∀ (n : Nat) (x : SystemId), inIsland g sel n x = true → inIsland g sel (n + 1) x = true := by
  intro n
  induction n with
  | zero =>
    intro x h
    simp [inIsland] at h
    simp [inIsland, h]
  | succ k ih =>
    intro x h
    simp only [inIsland, Bool.or_eq_true] at h ⊢
    rcases h with h | h
    · exact Or.inl h
    · right
      cases hp : g.parent x with
      | none => simp [hp] at h
      | some p =>
        rw [hp] at h
        exact ih p h

/-- Closure: a child of an island member is a member (with one more step of fuel). -/
theorem child_in_island (g : SystemGraph) (sel : SystemId → Bool) (n : Nat) (x y : SystemId)
    (hp : g.parent y = some x) (hx : inIsland g sel n x = true) :
    inIsland g sel (n + 1) y = true := by
  simp [inIsland, hp, hx]

/-- Selecting more never shrinks the island. -/
theorem island_mono_sel (g : SystemGraph) (sel sel' : SystemId → Bool)
    (hsub : ∀ z, sel z = true → sel' z = true) :
    ∀ (n : Nat) (x : SystemId), inIsland g sel n x = true → inIsland g sel' n x = true := by
  intro n
  induction n with
  | zero =>
    intro x h
    simp [inIsland] at h ⊢
    exact hsub x h
  | succ k ih =>
    intro x h
    simp only [inIsland, Bool.or_eq_true] at h ⊢
    rcases h with h | h
    · exact Or.inl (hsub x h)
    · right
      cases hp : g.parent x with
      | none => simp [hp] at h
      | some p =>
        rw [hp] at h
        exact ih p h

end PatchWork.Isolation
