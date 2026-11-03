/-!
# Influence edits — noninterference, guarded application, recovery (ADR 0022 D11)

A Work Space holds canonical files (what analyses read) and intent (pending proposals and their
events). Rust mirror: `pw_store::influence`, `pw_host::influence`.

- *Intent noninterference:* proposing, commenting and deciding change no canonical file, so any
  analysis defined over the canonical files is unchanged (`propose_files`, `record_files`,
  `analysis_unchanged`).
- *Guarded application:* `apply` writes only when the proposal is pending, its file still has
  the proposal's base, a person approved it, and it was not applied before; it writes exactly
  its own file (`apply_guarded`, `apply_writes_only_its_file`), and never twice (`apply_once`).
- *Recovery:* recording an interrupted application from what the file holds is idempotent and
  never records one whose file does not hold the applied bytes (`recover_idempotent`,
  `recover_sound`).
- *Conflict preservation:* merging two branches' events keeps every event of both, so concurrent
  incompatible decisions both stay visible (`merge_keeps_left`, `merge_keeps_right`).
- *Host-mediated consideration:* an admitted write names every pending proposal on its file
  (`write_considers`).

Scoped as the ADR says: hash equality is modelled as equality of the `Nat` standing for a
digest, and only writes through these transitions are covered (outside writes are detected, not
modelled).
-/

namespace PatchWork.Influence

structure Proposal where
  id    : Nat
  rev   : Nat
  file  : Nat
  base  : Nat
  after : Nat
deriving DecidableEq

structure St where
  files    : Nat → Nat
  pending  : List Proposal
  events   : List Nat
  approved : List Nat
  applied  : List (Nat × Nat)

/-- Any analysis is a function of the canonical files only. -/
def analysis (f : (Nat → Nat) → α) (s : St) : α := f s.files

def propose (s : St) (p : Proposal) : St := { s with pending := p :: s.pending }

/-- A comment, an accept or a decline: an event, nothing else. -/
def record (s : St) (e : Nat) : St := { s with events := e :: s.events }

theorem propose_files (s : St) (p : Proposal) : (propose s p).files = s.files := rfl

theorem record_files (s : St) (e : Nat) : (record s e).files = s.files := rfl

theorem analysis_unchanged (f : (Nat → Nat) → α) (s : St) (p : Proposal) (e : Nat) :
    analysis f (record (propose s p) e) = analysis f s := rfl

def ready (s : St) (p : Proposal) : Bool :=
  s.pending.contains p && s.files p.file == p.base && s.approved.contains p.id &&
    !s.applied.contains (p.id, p.rev)

def write (files : Nat → Nat) (f b : Nat) : Nat → Nat := fun g => if g = f then b else files g

def apply (s : St) (p : Proposal) : Option St :=
  if ready s p then
    some { s with files := write s.files p.file p.after, applied := (p.id, p.rev) :: s.applied }
  else none

theorem apply_guarded (s t : St) (p : Proposal) (h : apply s p = some t) :
    s.files p.file = p.base ∧ p.id ∈ s.approved ∧ p ∈ s.pending ∧ (p.id, p.rev) ∉ s.applied := by
  unfold apply at h
  split at h
  · rename_i hr
    simp only [ready, Bool.and_eq_true, beq_iff_eq, Bool.not_eq_true'] at hr
    obtain ⟨⟨⟨h1, h2⟩, h3⟩, h4⟩ := hr
    refine ⟨h2, by simpa using h3, by simpa using h1, ?_⟩
    simpa using h4
  · exact absurd h (by simp)

theorem apply_writes_only_its_file (s t : St) (p : Proposal) (h : apply s p = some t) (g : Nat)
    (hg : g ≠ p.file) : t.files g = s.files g := by
  unfold apply at h
  split at h
  · cases h
    simp [write, hg]
  · exact absurd h (by simp)

theorem apply_once (s t : St) (p : Proposal) (h : apply s p = some t) : apply t p = none := by
  unfold apply at h
  split at h
  · cases h
    simp [apply, ready]
  · exact absurd h (by simp)

/-- An interrupted application, recorded from what its file holds. -/
def recover (s : St) (p : Proposal) : St :=
  if s.files p.file = p.after ∧ (p.id, p.rev) ∉ s.applied then
    { s with applied := (p.id, p.rev) :: s.applied }
  else s

theorem recover_sound (s : St) (p : Proposal) (h : (p.id, p.rev) ∈ (recover s p).applied) :
    (p.id, p.rev) ∈ s.applied ∨ s.files p.file = p.after := by
  unfold recover at h
  split at h
  · rename_i hc
    exact Or.inr hc.1
  · exact Or.inl h

theorem recover_idempotent (s : St) (p : Proposal) : recover (recover s p) p = recover s p := by
  unfold recover
  split
  · rename_i hc
    simp [hc]
  · rfl

def merge (a b : List Nat) : List Nat := a ++ b

theorem merge_keeps_left (a b : List Nat) (e : Nat) (h : e ∈ a) : e ∈ merge a b := by
  simp [merge, h]

theorem merge_keeps_right (a b : List Nat) (e : Nat) (h : e ∈ b) : e ∈ merge a b := by
  simp [merge, h]

/-- A canonical write to file `f`, admitted only when it names every pending proposal on `f`. -/
def admitted (s : St) (f : Nat) (considered : List (Nat × Nat)) : Bool :=
  s.pending.all fun p => p.file != f || considered.contains (p.id, p.rev)

def canonicalWrite (s : St) (f b : Nat) (considered : List (Nat × Nat)) : Option St :=
  if admitted s f considered then some { s with files := write s.files f b } else none

theorem write_considers (s t : St) (f b : Nat) (c : List (Nat × Nat))
    (h : canonicalWrite s f b c = some t) (p : Proposal) (hp : p ∈ s.pending) (hf : p.file = f) :
    (p.id, p.rev) ∈ c := by
  unfold canonicalWrite at h
  split at h
  · rename_i ha
    simp only [admitted, List.all_eq_true, Bool.or_eq_true, bne_iff_ne, ne_eq,
      List.contains_iff_mem] at ha
    rcases ha p hp with h1 | h1
    · exact absurd hf h1
    · exact h1
  · exact absurd h (by simp)

end PatchWork.Influence
