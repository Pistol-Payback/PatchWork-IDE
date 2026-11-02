import PatchWorkProofs.Isolation

/-!
# Lifting Stitches to the visible level (renderer "Scenes", `docs/contracts/renderer.md`)

The render window draws one level of the System tree. Each end of a Stitch is **lifted** to its
nearest visible ancestor (itself, if visible); an edge whose two ends lift to the same node is
hidden at that level. `liftStitch_hidden` shows hiding loses no boundary: such a Stitch is
internal to that node's island (the island of `Isolation`). `lift_visible` shows every drawn
edge joins visible nodes.

Rust mirror: the `acf` plugin's graph engine (PatchWork-Plugins, `acf/native/src/graph/scene.rs`,
`lift` in `project`; `pw_render::scene` until phase C2), which also follows non-owning parents
(groups, ADR 0011) after the owning one; this model covers the owning tree (`parent`).
-/

namespace PatchWork.Lift

open PatchWork PatchWork.Isolation

/-- The nearest ancestor of `x` (or `x`) visible at this level, within `n` `parent` steps. -/
def lift (g : SystemGraph) (vis : SystemId → Bool) : Nat → SystemId → Option SystemId
  | 0, x => if vis x then some x else none
  | n + 1, x =>
    if vis x then some x
    else
      match g.parent x with
      | some p => lift g vis n p
      | none => none

/-- A lifted end is always a visible node. -/
theorem lift_visible (g : SystemGraph) (vis : SystemId → Bool) :
    ∀ (n : Nat) (x v : SystemId), lift g vis n x = some v → vis v = true := by
  intro n
  induction n with
  | zero =>
    intro x v h
    by_cases hv : vis x = true
    · simp [lift, hv] at h
      subst h
      exact hv
    · simp [lift, hv] at h
  | succ k ih =>
    intro x v h
    by_cases hv : vis x = true
    · simp [lift, hv] at h
      subst h
      exact hv
    · cases hp : g.parent x with
      | none => simp [lift, hv, hp] at h
      | some p =>
        simp [lift, hv, hp] at h
        exact ih p v h

/-- Lifting stays inside the island of the node it lands on. -/
theorem lift_in_island (g : SystemGraph) (vis : SystemId → Bool) :
    ∀ (n : Nat) (x v : SystemId), lift g vis n x = some v →
      inIsland g (fun z => z == v) n x = true := by
  intro n
  induction n with
  | zero =>
    intro x v h
    by_cases hv : vis x = true
    · simp [lift, hv] at h
      subst h
      simp [inIsland]
    · simp [lift, hv] at h
  | succ k ih =>
    intro x v h
    by_cases hv : vis x = true
    · simp [lift, hv] at h
      subst h
      simp [inIsland]
    · cases hp : g.parent x with
      | none => simp [lift, hv, hp] at h
      | some p =>
        simp [lift, hv, hp] at h
        have hi := ih p v h
        simp [inIsland, hp, hi]

/-- **liftStitch**: a Stitch whose owner and caller lift to the same visible node is internal to
    that node's island, so hiding it at this level hides no boundary crossing. -/
theorem liftStitch_hidden (g : SystemGraph) (vis : SystemId → Bool) (n : Nat) (s : Crossing)
    (v : SystemId) (ho : lift g vis n s.owner = some v) (hc : lift g vis n s.caller = some v) :
    side (inIsland g (fun z => z == v) n) s = .internal := by
  rw [side_internal_iff]
  exact ⟨lift_in_island g vis n s.owner v ho, lift_in_island g vis n s.caller v hc⟩

/-- A drawn edge joins visible nodes: both lifted ends are visible. -/
theorem liftStitch_drawn (g : SystemGraph) (vis : SystemId → Bool) (n : Nat) (s : Crossing)
    (v w : SystemId) (ho : lift g vis n s.owner = some v) (hc : lift g vis n s.caller = some w) :
    vis v = true ∧ vis w = true :=
  ⟨lift_visible g vis n s.owner v ho, lift_visible g vis n s.caller w hc⟩

end PatchWork.Lift
