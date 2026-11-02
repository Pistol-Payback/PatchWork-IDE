import PatchWorkProofs.SystemGraph

/-!
# Mounting repositories — composing System graphs (ADR 0018, W1c)

A Work Space ACF mounts each repository's architecture ACF and names its blocks with the
repository's id (`patchwork/sys.host`). In the model, a mount is a **renaming** of a graph's ids
by a qualifier, the Work Space's view is the **union** of the renamed graphs, and the Stitches the
Work Space ACF declares between repositories are added on top (`SystemGraph.addStitch`).

The theorems say why `patchwork check` may check each repository on its own and then only the
Work Space's own Stitches: qualifying by an injective function keeps a well-formed graph well
formed (`rename_wellFormed`), and the union of well-formed graphs over disjoint Systems is well
formed (`union_wellFormed`). Each cross-repository Stitch then goes through
`addStitch_wellFormed`, exactly as a Stitch inside one repository does.
-/

namespace PatchWork

namespace Endpoint

def rename (fs fe : Nat → Nat) (e : Endpoint) : Endpoint :=
  ⟨fe e.id, fs e.owner⟩

end Endpoint

namespace Stitch

def rename (fs fe ft : Nat → Nat) (s : Stitch) : Stitch :=
  ⟨ft s.id, fs s.a, fs s.b, s.endpoints.map fe⟩

end Stitch

namespace SystemGraph

/-- The graph with every System, Endpoint and Stitch id renamed: `fs`, `fe`, `ft` qualify ids
    with the mount's repository (`sys.host` ↦ `patchwork/sys.host`). -/
def rename (fs fe ft : Nat → Nat) (g : SystemGraph) : SystemGraph where
  systems   := g.systems.map fs
  parent    := fun x =>
    match g.systems.find? (fun y => fs y == x) with
    | some y => (g.parent y).map fs
    | none   => none
  endpoints := g.endpoints.map (Endpoint.rename fs fe)
  stitches  := g.stitches.map (Stitch.rename fs fe ft)

/-- Qualifying ids by an injective renaming of Systems keeps a well-formed graph well formed:
    a repository checked on its own stays valid when mounted. -/
theorem rename_wellFormed (fs fe ft : Nat → Nat) (g : SystemGraph)
    (hinj : ∀ x y, fs x = fs y → x = y) (hg : g.WellFormed) :
    (g.rename fs fe ft).WellFormed := by
  obtain ⟨hall, hpair⟩ := hg
  refine ⟨?_, ?_⟩
  · intro t ht
    simp only [rename, List.mem_map] at ht
    obtain ⟨s, hs, rfl⟩ := ht
    obtain ⟨ha, hb, hne, he⟩ := hall s hs
    refine ⟨List.mem_map_of_mem ha, List.mem_map_of_mem hb, ?_, ?_⟩
    · exact fun h => hne (hinj _ _ h)
    · intro x hx
      simp only [Stitch.rename, List.mem_map] at hx
      obtain ⟨e, he', rfl⟩ := hx
      obtain ⟨ep, hep, hid, ho⟩ := he e he'
      refine ⟨ep.rename fs fe, List.mem_map_of_mem hep, by simp [Endpoint.rename, hid], ?_⟩
      rcases ho with ho | ho
      · exact Or.inl (by simp [Endpoint.rename, Stitch.rename, ho])
      · exact Or.inr (by simp [Endpoint.rename, Stitch.rename, ho])
  · simp only [rename]
    refine List.Pairwise.map _ ?_ hpair
    intro s t hst
    simp only [Stitch.samePair, Stitch.joins, Stitch.rename, Bool.or_eq_false_iff,
      Bool.and_eq_false_iff, beq_eq_false_iff_ne, ne_eq] at hst ⊢
    obtain ⟨h1, h2⟩ := hst
    refine ⟨?_, ?_⟩
    · rcases h1 with h | h
      · exact Or.inl fun e => h (hinj _ _ e)
      · exact Or.inr fun e => h (hinj _ _ e)
    · rcases h2 with h | h
      · exact Or.inl fun e => h (hinj _ _ e)
      · exact Or.inr fun e => h (hinj _ _ e)

/-- Two mounted graphs side by side: the Work Space's view before its own Stitches. -/
def union (g h : SystemGraph) : SystemGraph where
  systems   := g.systems ++ h.systems
  parent    := fun x => if x ∈ g.systems then g.parent x else h.parent x
  endpoints := g.endpoints ++ h.endpoints
  stitches  := g.stitches ++ h.stitches

/-- A well-formed Stitch stays well formed in a larger graph. -/
theorem Stitch.wellFormed_mono {g h : SystemGraph} {s : Stitch}
    (hsys : ∀ x ∈ g.systems, x ∈ h.systems) (heps : ∀ e ∈ g.endpoints, e ∈ h.endpoints)
    (hs : s.WellFormed g) : s.WellFormed h := by
  obtain ⟨ha, hb, hne, he⟩ := hs
  refine ⟨hsys _ ha, hsys _ hb, hne, ?_⟩
  intro x hx
  obtain ⟨ep, hep, hid, ho⟩ := he x hx
  exact ⟨ep, heps _ hep, hid, ho⟩

/-- The union of well-formed graphs over disjoint Systems is well formed: mounting several
    repositories needs no check beyond each repository's own. -/
theorem union_wellFormed (g h : SystemGraph) (hg : g.WellFormed) (hh : h.WellFormed)
    (hdisj : ∀ x ∈ g.systems, x ∉ h.systems) : (g.union h).WellFormed := by
  obtain ⟨gall, gpair⟩ := hg
  obtain ⟨hall, hpair⟩ := hh
  have gsub : ∀ x ∈ g.systems, x ∈ (g.union h).systems :=
    fun x hx => List.mem_append_left _ hx
  have hsub : ∀ x ∈ h.systems, x ∈ (g.union h).systems :=
    fun x hx => List.mem_append_right _ hx
  have gesub : ∀ e ∈ g.endpoints, e ∈ (g.union h).endpoints :=
    fun e he => List.mem_append_left _ he
  have hesub : ∀ e ∈ h.endpoints, e ∈ (g.union h).endpoints :=
    fun e he => List.mem_append_right _ he
  refine ⟨?_, ?_⟩
  · intro t ht
    simp only [union, List.mem_append] at ht
    rcases ht with ht | ht
    · exact Stitch.wellFormed_mono gsub gesub (gall t ht)
    · exact Stitch.wellFormed_mono hsub hesub (hall t ht)
  · simp only [union]
    refine List.pairwise_append.mpr ⟨gpair, hpair, ?_⟩
    intro s hs t ht
    -- `s` joins Systems of `g`, `t` Systems of `h`: they cannot join the same pair.
    obtain ⟨sa, -, -, -⟩ := gall s hs
    obtain ⟨ta, tb, -, -⟩ := hall t ht
    simp only [Stitch.samePair, Stitch.joins, Bool.or_eq_false_iff, Bool.and_eq_false_iff,
      beq_eq_false_iff_ne, ne_eq]
    refine ⟨Or.inl fun e => hdisj _ sa (e ▸ ta), Or.inr fun e => hdisj _ sa (e ▸ tb)⟩

end SystemGraph
end PatchWork
