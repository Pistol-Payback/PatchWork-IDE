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
- *Host-mediated consideration:* an admitted write names every pending proposal on its file at
  its current revision, each with a recorded decision about that revision (`write_considers`,
  `write_decided`).
- *Dependencies:* a proposal is applied only after what it depends on (`depends_applied`).
- *The Apply protocol* (`Op`, `Sys`): a reservation per exact revision held with an OS lock, a
  durable prepared record made only over the base, the write, the apply event and the completed
  record; a crash releases the locks and keeps the files and records. Reservations are exclusive
  (`reserve_exclusive`); a prepared record means the base was there (`prepare_needs_base`); the
  apply event is recorded at most once (`complete_once`); recovery never touches a live
  reservation (`recover_respects_live`), records an event only when the file holds the expected
  content (`recover_sound'`), and is idempotent (`recover_idempotent'`).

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
  /-- Decisions recorded as events, each about one revision: `(proposal, revision)`. -/
  decided  : List (Nat × Nat)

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

/-- A canonical write to file `f`, admitted only when it names every pending proposal on `f` at
its current revision, with a decision recorded about that revision. -/
def admitted (s : St) (f : Nat) (considered : List (Nat × Nat)) : Bool :=
  s.pending.all fun p =>
    p.file != f || (considered.contains (p.id, p.rev) && s.decided.contains (p.id, p.rev))

def canonicalWrite (s : St) (f b : Nat) (considered : List (Nat × Nat)) : Option St :=
  if admitted s f considered then some { s with files := write s.files f b } else none

theorem write_considers (s t : St) (f b : Nat) (c : List (Nat × Nat))
    (h : canonicalWrite s f b c = some t) (p : Proposal) (hp : p ∈ s.pending) (hf : p.file = f) :
    (p.id, p.rev) ∈ c := by
  unfold canonicalWrite at h
  split at h
  · rename_i ha
    simp only [admitted, List.all_eq_true, Bool.or_eq_true, bne_iff_ne, ne_eq, Bool.and_eq_true,
      List.contains_iff_mem] at ha
    rcases ha p hp with h1 | h1
    · exact absurd hf h1
    · exact h1.1
  · exact absurd h (by simp)

theorem write_decided (s t : St) (f b : Nat) (c : List (Nat × Nat))
    (h : canonicalWrite s f b c = some t) (p : Proposal) (hp : p ∈ s.pending) (hf : p.file = f) :
    (p.id, p.rev) ∈ s.decided := by
  unfold canonicalWrite at h
  split at h
  · rename_i ha
    simp only [admitted, List.all_eq_true, Bool.or_eq_true, bne_iff_ne, ne_eq, Bool.and_eq_true,
      List.contains_iff_mem] at ha
    rcases ha p hp with h1 | h1
    · exact absurd hf h1
    · exact h1.2
  · exact absurd h (by simp)

/-- A proposal is applied only after everything it depends on is applied. -/
def dependsMet (applied deps : List Nat) : Bool := deps.all fun d => applied.contains d

theorem depends_applied (applied deps : List Nat) (h : dependsMet applied deps = true) (d : Nat)
    (hd : d ∈ deps) : d ∈ applied := by
  simp only [dependsMet, List.all_eq_true, List.contains_iff_mem] at h
  exact h d hd

/-! ## The Apply protocol -/

/-- One Apply: the exact revision `key = (proposal, revision)`, its file, the base it needs and
the content it writes. -/
structure Op where
  key    : Nat × Nat
  file   : Nat
  before : Nat
  after  : Nat

structure Sys where
  files     : Nat → Nat
  /-- Live reservations (OS locks): released by a crash. -/
  held      : List (Nat × Nat)
  /-- Durable prepared records. -/
  prepared  : List (Nat × Nat)
  /-- Apply events (and completed records). -/
  applied   : List (Nat × Nat)

def reserve (s : Sys) (k : Nat × Nat) : Option Sys :=
  if k ∈ s.held then none else some { s with held := k :: s.held }

theorem reserve_exclusive (s t : Sys) (k : Nat × Nat) (h : reserve s k = some t) :
    reserve t k = none := by
  unfold reserve at h
  split at h
  · exact absurd h (by simp)
  · cases h
    simp [reserve]

/-- The prepared record, only under the reservation, over the base, and never for an applied
revision. -/
def prepare (s : Sys) (o : Op) : Option Sys :=
  if o.key ∈ s.held ∧ s.files o.file = o.before ∧ o.key ∉ s.applied ∧ o.key ∉ s.prepared then
    some { s with prepared := o.key :: s.prepared }
  else none

theorem prepare_needs_base (s t : Sys) (o : Op) (h : prepare s o = some t) :
    s.files o.file = o.before ∧ o.key ∈ s.held := by
  unfold prepare at h
  split at h
  · rename_i hc
    exact ⟨hc.2.1, hc.1⟩
  · exact absurd h (by simp)

/-- The write, under the reservation, of a prepared operation. -/
def writeOp (s : Sys) (o : Op) : Option Sys :=
  if o.key ∈ s.held ∧ o.key ∈ s.prepared then
    some { s with files := write s.files o.file o.after }
  else none

/-- The apply event and the completed record: idempotent by the exact revision. -/
def complete (s : Sys) (o : Op) : Sys :=
  if o.key ∈ s.applied then s
  else { s with applied := o.key :: s.applied, prepared := s.prepared.filter (· != o.key) }

theorem complete_once (s : Sys) (o : Op) : complete (complete s o) o = complete s o := by
  unfold complete
  split
  · simp_all
  · simp

/-- A crash: the OS releases every reservation; files and records stay. -/
def crash (s : Sys) : Sys := { s with held := [] }

/-- Recovery of a prepared operation: never under a live reservation; committed (event recorded)
only when the file holds the expected content; abandoned when it holds the base; otherwise left
as it is (diverged, or unreadable: unresolved). -/
def recover' (s : Sys) (o : Op) : Sys :=
  if o.key ∈ s.held ∨ o.key ∉ s.prepared then s
  else if s.files o.file = o.after then complete s o
  else if s.files o.file = o.before then { s with prepared := s.prepared.filter (· != o.key) }
  else s

theorem recover_respects_live (s : Sys) (o : Op) (h : o.key ∈ s.held) : recover' s o = s := by
  simp [recover', h]

theorem recover_sound' (s : Sys) (o : Op) (h : o.key ∈ (recover' s o).applied) :
    o.key ∈ s.applied ∨ s.files o.file = o.after := by
  unfold recover' at h
  split at h
  · exact Or.inl h
  · split at h
    · rename_i _ hf
      exact Or.inr hf
    · split at h
      · exact Or.inl h
      · exact Or.inl h

theorem recover_idempotent' (s : Sys) (o : Op) : recover' (recover' s o) o = recover' s o := by
  by_cases h1 : o.key ∈ s.held ∨ o.key ∉ s.prepared
  · simp [recover', h1]
  · have hh : o.key ∉ s.held := fun h => h1 (Or.inl h)
    have hp : o.key ∈ s.prepared := by
      cases Classical.em (o.key ∈ s.prepared) with
      | inl h => exact h
      | inr h => exact absurd (Or.inr h) h1
    by_cases h2 : s.files o.file = o.after
    · by_cases h4 : o.key ∈ s.applied
      · simp [recover', complete, hh, hp, h2, h4]
      · simp [recover', complete, hh, hp, h2, h4]
    · by_cases h3 : s.files o.file = o.before
      · have hba : o.before ≠ o.after := fun e => h2 (h3.trans e)
        simp [recover', hh, hp, h3, hba]
      · simp [recover', hh, hp, h2, h3]

end PatchWork.Influence
