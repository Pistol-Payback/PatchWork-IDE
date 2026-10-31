/-!
# System graph — formal model

The Lean model of the `patchwork-architecture` plugin (`architecture.system`, `architecture.stitch`).
Systems form a tree (via `parent`); Stitches connect two Systems, are owned by one of them
and called by the other. Every mutating operation the CLI exposes on the System tree gets a
preservation theorem here, and every `check` function gets a soundness theorem so the Rust
implementation can run the decidable checker instead of trusting itself.
-/

namespace PatchWork

abbrev SystemId := Nat
abbrev StitchId := Nat

/-- A Stitch is a function/API call across a System boundary. -/
structure Stitch where
  id     : StitchId
  owner  : SystemId
  caller : SystemId
  deriving Repr, DecidableEq

structure SystemGraph where
  systems  : List SystemId
  parent   : SystemId → Option SystemId
  stitches : List Stitch

namespace Stitch

/-- Both ends of a Stitch are declared Systems (`block.required-link` + `block.link-target-*`). -/
def WellFormed (g : SystemGraph) (s : Stitch) : Prop :=
  s.owner ∈ g.systems ∧ s.caller ∈ g.systems

def check (g : SystemGraph) (s : Stitch) : Bool :=
  g.systems.contains s.owner && g.systems.contains s.caller

theorem check_iff (g : SystemGraph) (s : Stitch) : s.check g = true ↔ s.WellFormed g := by
  simp [check, WellFormed]

end Stitch

namespace SystemGraph

def WellFormed (g : SystemGraph) : Prop :=
  ∀ s ∈ g.stitches, s.WellFormed g

def check (g : SystemGraph) : Bool :=
  g.stitches.all (·.check g)

/-- The decidable checker is sound and complete for `WellFormed`. -/
theorem check_iff (g : SystemGraph) : g.check = true ↔ g.WellFormed := by
  simp [check, WellFormed, Stitch.check_iff]

def addStitch (g : SystemGraph) (s : Stitch) : SystemGraph :=
  { g with stitches := s :: g.stitches }

/-- `patchwork stitch add` preserves well-formedness when its precondition holds. -/
theorem addStitch_wellFormed (g : SystemGraph) (s : Stitch)
    (hg : g.WellFormed) (hs : s.WellFormed g) : (g.addStitch s).WellFormed := by
  intro t ht
  simp only [addStitch, List.mem_cons] at ht
  rcases ht with rfl | ht
  · exact hs
  · exact hg t ht

def addSystem (g : SystemGraph) (id : SystemId) (parent : Option SystemId) : SystemGraph :=
  { g with
    systems := id :: g.systems
    parent  := fun x => if x = id then parent else g.parent x }

/-- Declaring a new System never breaks existing Stitches. -/
theorem addSystem_wellFormed (g : SystemGraph) (id : SystemId) (p : Option SystemId)
    (hg : g.WellFormed) : (g.addSystem id p).WellFormed := by
  intro t ht
  obtain ⟨ho, hc⟩ := hg t ht
  exact ⟨List.mem_cons_of_mem _ ho, List.mem_cons_of_mem _ hc⟩

/-- Systems touched by any Stitch: removing one would orphan a Stitch. -/
def stitched (g : SystemGraph) (id : SystemId) : Bool :=
  g.stitches.any fun s => s.owner == id || s.caller == id

def removeSystem (g : SystemGraph) (id : SystemId) : SystemGraph :=
  { g with systems := g.systems.filter (· != id) }

/-- `patchwork system remove` is safe exactly when the System has no Stitches. -/
theorem removeSystem_wellFormed (g : SystemGraph) (id : SystemId)
    (hg : g.WellFormed) (hfree : g.stitched id = false) : (g.removeSystem id).WellFormed := by
  intro t ht
  obtain ⟨ho, hc⟩ := hg t ht
  simp only [stitched, List.any_eq_false, Bool.or_eq_true, beq_iff_eq, not_or] at hfree
  obtain ⟨hno, hnc⟩ := hfree t ht
  simp only [Stitch.WellFormed, removeSystem, List.mem_filter, bne_iff_ne, ne_eq]
  exact ⟨⟨ho, hno⟩, ⟨hc, hnc⟩⟩

end SystemGraph
end PatchWork
