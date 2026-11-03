/-!
# Fact generations — publication, crashes and retirement (ADR 0021)

The catalogue holds numbered generations, each naming the sealed segment files it reads, the
segment files on disk, and the generations readers pin. Rust mirror: `pw_index::generations`.

- `publish` writes a candidate's segments, then its manifest, and only when the candidate's
  input token is the current one (a stale analysis is refused: `publish_refuses_stale`).
- A publisher killed after its segments are durable and before its manifest is renamed into place
  leaves extra files and no new generation (`crash`).
- `retire` drops old generations no reader pins, then the files no remaining generation names.

`Sound` says every segment a generation names is on disk. Every step keeps it, so a reader of any
published generation finds all of its segments; retirement never drops a pinned generation
(`retire_keeps_pinned`) nor a segment a retained generation shares (`retire_keeps_named`).
-/

namespace PatchWork.Facts

structure Gen where
  id    : Nat
  token : Nat
  segs  : List Nat

structure Catalogue where
  gens  : List Gen
  pins  : List Nat
  files : List Nat

/-- Every segment a generation names is on disk. -/
def Sound (c : Catalogue) : Prop :=
  ∀ g ∈ c.gens, ∀ s ∈ g.segs, s ∈ c.files

/-- Segments first, then the manifest; refused unless the candidate's inputs are current. -/
def publish (c : Catalogue) (current : Nat) (g : Gen) : Catalogue :=
  if g.token = current then { c with files := g.segs ++ c.files, gens := g :: c.gens } else c

/-- Killed between its durable segments and its manifest's rename. -/
def crash (c : Catalogue) (g : Gen) : Catalogue :=
  { c with files := g.segs ++ c.files }

/-- Retire every generation `keep` does not keep and no reader pins; then remove the files no
    remaining generation names. -/
def retire (c : Catalogue) (keep : Nat → Bool) : Catalogue :=
  let gens := c.gens.filter (fun g => keep g.id || c.pins.contains g.id)
  { c with gens := gens, files := c.files.filter (fun s => gens.any (fun g => g.segs.contains s)) }

theorem publish_refuses_stale (c : Catalogue) (current : Nat) (g : Gen)
    (h : g.token ≠ current) : publish c current g = c := by
  simp [publish, h]

theorem publish_sound (c : Catalogue) (current : Nat) (g : Gen) (hc : Sound c) :
    Sound (publish c current g) := by
  unfold publish
  split
  · intro x hx s hs
    simp only [List.mem_cons] at hx
    simp only [List.mem_append]
    rcases hx with rfl | hx
    · exact Or.inl hs
    · exact Or.inr (hc x hx s hs)
  · exact hc

theorem crash_sound (c : Catalogue) (g : Gen) (hc : Sound c) : Sound (crash c g) := by
  intro x hx s hs
  simp only [crash, List.mem_append]
  exact Or.inr (hc x hx s hs)

theorem retire_sound (c : Catalogue) (keep : Nat → Bool) (hc : Sound c) :
    Sound (retire c keep) := by
  intro x hx s hs
  simp only [retire, List.mem_filter] at hx ⊢
  refine ⟨hc x hx.1 s hs, ?_⟩
  simp only [List.any_eq_true, List.mem_filter, List.contains_iff_mem]
  exact ⟨x, hx, hs⟩

theorem retire_keeps_pinned (c : Catalogue) (keep : Nat → Bool) (g : Gen)
    (hg : g ∈ c.gens) (hp : g.id ∈ c.pins) : g ∈ (retire c keep).gens := by
  simp only [retire, List.mem_filter, Bool.or_eq_true, List.contains_iff_mem]
  exact ⟨hg, Or.inr hp⟩

theorem retire_keeps_named (c : Catalogue) (keep : Nat → Bool) (hc : Sound c) (g : Gen)
    (hg : g ∈ (retire c keep).gens) (s : Nat) (hs : s ∈ g.segs) : s ∈ (retire c keep).files :=
  retire_sound c keep hc g hg s hs

end PatchWork.Facts
