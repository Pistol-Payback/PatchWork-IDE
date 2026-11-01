/-!
# System graph — formal model

The Lean model of the `patchwork-architecture` plugin (`architecture.system`,
`architecture.endpoint`, `architecture.stitch`; ADR 0013). Systems form a tree (via `parent`,
the System's `owner` slot — ADR 0014: ownership, not placement, so a function gives each System
one owner by construction) and own **Endpoints** (functions in their code). A **Stitch** joins two Systems — one Stitch per
pair — and references Endpoints owned by either of them. Each side whose Endpoints a Stitch
references gives one directed **crossing**: from the other side (caller) into it (owner).
Isolation and lifting reason about crossings. Every mutating operation the CLI exposes gets a
preservation theorem here, and every `check` function a soundness theorem, so the Rust
implementation can run the decidable checker instead of trusting itself.
-/

namespace PatchWork

abbrev SystemId := Nat
abbrev EndpointId := Nat
abbrev StitchId := Nat

/-- A function or API in a System's code that another System reaches. -/
structure Endpoint where
  id    : EndpointId
  owner : SystemId
  deriving Repr, DecidableEq

/-- The connection between two Systems: the Endpoints of either one the other uses. -/
structure Stitch where
  id        : StitchId
  a         : SystemId
  b         : SystemId
  endpoints : List EndpointId
  deriving Repr, DecidableEq

/-- One direction of a Stitch: `caller` uses Endpoints `owner` owns (a provider / consumer
    pair, as isolation classifies it). -/
structure Crossing where
  stitch : StitchId
  owner  : SystemId
  caller : SystemId
  deriving Repr, DecidableEq

structure SystemGraph where
  systems   : List SystemId
  parent    : SystemId → Option SystemId
  endpoints : List Endpoint
  stitches  : List Stitch

namespace Stitch

/-- Whether `s` joins `x` and `y`, in either order. -/
def joins (s : Stitch) (x y : SystemId) : Bool :=
  (s.a == x && s.b == y) || (s.a == y && s.b == x)

/-- `block.crossing-unique`: two Stitches never join the same pair. -/
def samePair (s t : Stitch) : Bool :=
  t.joins s.a s.b

/-- Both sides are declared, different Systems (`block.crossing-two-sides`), and every Endpoint
    it references exists and is owned by one of them (`block.crossing-via-owned`). -/
def WellFormed (g : SystemGraph) (s : Stitch) : Prop :=
  s.a ∈ g.systems ∧ s.b ∈ g.systems ∧ s.a ≠ s.b ∧
    ∀ e ∈ s.endpoints, ∃ ep ∈ g.endpoints, ep.id = e ∧ (ep.owner = s.a ∨ ep.owner = s.b)

def check (g : SystemGraph) (s : Stitch) : Bool :=
  g.systems.contains s.a && g.systems.contains s.b && s.a != s.b &&
    s.endpoints.all fun e =>
      g.endpoints.any fun ep => ep.id == e && (ep.owner == s.a || ep.owner == s.b)

theorem check_iff (g : SystemGraph) (s : Stitch) : s.check g = true ↔ s.WellFormed g := by
  simp [check, WellFormed, and_assoc]

/-- Whether `s` references an Endpoint that `o` owns. -/
def uses (g : SystemGraph) (s : Stitch) (o : SystemId) : Bool :=
  s.endpoints.any fun e => g.endpoints.any fun ep => ep.id == e && ep.owner == o

/-- The directions of `s`: into `b` when it uses `b`'s Endpoints, into `a` when it uses `a`'s
    (`pw_isolate::crossings`). -/
def crossings (g : SystemGraph) (s : Stitch) : List Crossing :=
  (if s.uses g s.b then [⟨s.id, s.b, s.a⟩] else []) ++
    (if s.uses g s.a then [⟨s.id, s.a, s.b⟩] else [])

/-- Every direction of a Stitch runs between its two Systems, one into the other. -/
theorem crossing_joins (g : SystemGraph) (s : Stitch) (c : Crossing)
    (h : c ∈ s.crossings g) :
    c.stitch = s.id ∧ ((c.owner = s.b ∧ c.caller = s.a) ∨ (c.owner = s.a ∧ c.caller = s.b)) := by
  unfold crossings at h
  split at h <;> split at h <;> simp at h <;> (try rcases h with rfl | rfl) <;> (try subst h) <;>
    simp

end Stitch

namespace SystemGraph

/-- Every Stitch is well formed and no two join the same pair. -/
def WellFormed (g : SystemGraph) : Prop :=
  (∀ s ∈ g.stitches, s.WellFormed g) ∧ g.stitches.Pairwise fun s t => s.samePair t = false

def check (g : SystemGraph) : Bool :=
  g.stitches.all (·.check g) && decide (g.stitches.Pairwise fun s t => s.samePair t = false)

/-- The decidable checker is sound and complete for `WellFormed`. -/
theorem check_iff (g : SystemGraph) : g.check = true ↔ g.WellFormed := by
  simp [check, WellFormed, Stitch.check_iff]

def addStitch (g : SystemGraph) (s : Stitch) : SystemGraph :=
  { g with stitches := s :: g.stitches }

/-- Adding a Stitch preserves well-formedness when it is well formed and joins a pair no other
    Stitch joins. -/
theorem addStitch_wellFormed (g : SystemGraph) (s : Stitch)
    (hg : g.WellFormed) (hs : s.WellFormed g) (hfresh : ∀ t ∈ g.stitches, s.samePair t = false) :
    (g.addStitch s).WellFormed := by
  obtain ⟨hall, hpair⟩ := hg
  refine ⟨?_, List.Pairwise.cons hfresh hpair⟩
  intro t ht
  simp only [addStitch, List.mem_cons] at ht
  rcases ht with rfl | ht
  · exact hs
  · exact hall t ht

def addSystem (g : SystemGraph) (id : SystemId) (parent : Option SystemId) : SystemGraph :=
  { g with
    systems := id :: g.systems
    parent  := fun x => if x = id then parent else g.parent x }

/-- Declaring a new System never breaks existing Stitches. -/
theorem addSystem_wellFormed (g : SystemGraph) (id : SystemId) (p : Option SystemId)
    (hg : g.WellFormed) : (g.addSystem id p).WellFormed := by
  obtain ⟨hall, hpair⟩ := hg
  refine ⟨?_, hpair⟩
  intro t ht
  obtain ⟨ha, hb, hne, he⟩ := hall t ht
  exact ⟨List.mem_cons_of_mem _ ha, List.mem_cons_of_mem _ hb, hne, he⟩

def addEndpoint (g : SystemGraph) (e : Endpoint) : SystemGraph :=
  { g with endpoints := e :: g.endpoints }

/-- Giving a System a new Endpoint never breaks existing Stitches. -/
theorem addEndpoint_wellFormed (g : SystemGraph) (e : Endpoint) (hg : g.WellFormed) :
    (g.addEndpoint e).WellFormed := by
  obtain ⟨hall, hpair⟩ := hg
  refine ⟨?_, hpair⟩
  intro t ht
  obtain ⟨ha, hb, hne, he⟩ := hall t ht
  refine ⟨ha, hb, hne, ?_⟩
  intro x hx
  obtain ⟨ep, hep, hid, ho⟩ := he x hx
  exact ⟨ep, List.mem_cons_of_mem _ hep, hid, ho⟩

/-- Systems a Stitch joins: removing one would orphan a Stitch. -/
def stitched (g : SystemGraph) (id : SystemId) : Bool :=
  g.stitches.any fun s => s.a == id || s.b == id

def removeSystem (g : SystemGraph) (id : SystemId) : SystemGraph :=
  { g with systems := g.systems.filter (· != id) }

/-- `patchwork system remove` is safe exactly when no Stitch joins the System. -/
theorem removeSystem_wellFormed (g : SystemGraph) (id : SystemId)
    (hg : g.WellFormed) (hfree : g.stitched id = false) : (g.removeSystem id).WellFormed := by
  obtain ⟨hall, hpair⟩ := hg
  refine ⟨?_, hpair⟩
  intro t ht
  obtain ⟨ha, hb, hne, he⟩ := hall t ht
  simp only [stitched, List.any_eq_false, Bool.or_eq_true, beq_iff_eq, not_or] at hfree
  obtain ⟨hna, hnb⟩ := hfree t ht
  simp only [Stitch.WellFormed, removeSystem, List.mem_filter, bne_iff_ne, ne_eq]
  exact ⟨⟨ha, hna⟩, ⟨hb, hnb⟩, hne, he⟩

end SystemGraph
end PatchWork
