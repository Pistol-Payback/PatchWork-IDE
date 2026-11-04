/-!
# PatchScript jobs — isolation and the one outcome (ADR 0025 decisions 8 and 14)

A run's jobs merge into one outcome, and it passes only if there was a job and every one passed
(`merge_passed_iff`), which `Outcome::merge` in `pw_script::console` mirrors. A job's access is what
it reads and writes; two jobs may run side by side when each writes nothing the other touches
(`Independent`, the symmetric condition of Nif Kit's scheduling design, `access::block_reason`).
Jobs writing only their own distinct blocks are independent (`own_block_independent`), read-only
jobs always are (`read_only_independent`), and independent writes commute (`update_comm`), so the
order they compose in doesn't change the document.

What's modelled is the rule the scheduler checks, not its dispatch: that a run's result doesn't
depend on timing is tested in Rust, across worker counts.
-/

namespace PatchWork

namespace Script

inductive Outcome
  | passed
  | inconclusive
  | failed
  | crashed
  | cancelled
  deriving DecidableEq, Repr

namespace Outcome

def rank : Outcome → Nat
  | passed => 0
  | inconclusive => 1
  | failed => 2
  | crashed => 3
  | cancelled => 4

def worst (a b : Outcome) : Outcome :=
  if b.rank > a.rank then b else a

/-- One outcome for many jobs: no job is never a pass. -/
def merge : List Outcome → Outcome
  | [] => inconclusive
  | o :: os => os.foldl worst o

theorem rank_zero {a : Outcome} (h : a.rank = 0) : a = passed := by
  cases a <;> simp [rank] at h ⊢

theorem worst_passed {a b : Outcome} (h : worst a b = passed) : a = passed ∧ b = passed := by
  cases a <;> cases b <;> simp [worst, rank] at h ⊢

theorem foldl_passed (os : List Outcome) (a : Outcome)
    (h : os.foldl worst a = passed) : a = passed ∧ ∀ o ∈ os, o = passed := by
  induction os generalizing a with
  | nil => simpa using h
  | cons x xs ih =>
    have h' := ih (worst a x) (by simpa [List.foldl] using h)
    have hw := worst_passed h'.1
    constructor
    · exact hw.1
    · intro o ho
      cases List.mem_cons.mp ho with
      | inl e => exact e ▸ hw.2
      | inr m => exact h'.2 o m

theorem foldl_of_passed (os : List Outcome) (h : ∀ o ∈ os, o = passed) :
    os.foldl worst passed = passed := by
  induction os with
  | nil => rfl
  | cons x xs ih =>
    have hx : x = passed := h x (List.mem_cons_self ..)
    subst hx
    have : worst passed passed = passed := by decide
    simpa [List.foldl, this] using ih (fun o m => h o (List.mem_cons_of_mem _ m))

/-- A run passes exactly when it had a job and every job passed. -/
theorem merge_passed_iff (l : List Outcome) :
    merge l = passed ↔ l ≠ [] ∧ ∀ o ∈ l, o = passed := by
  cases l with
  | nil => simp [merge]
  | cons o os =>
    constructor
    · intro h
      have := foldl_passed os o h
      refine ⟨by simp, ?_⟩
      intro x hx
      cases List.mem_cons.mp hx with
      | inl e => exact e ▸ this.1
      | inr m => exact this.2 x m
    · intro ⟨_, h⟩
      have ho : o = passed := h o (List.mem_cons_self ..)
      subst ho
      exact foldl_of_passed os (fun x m => h x (List.mem_cons_of_mem _ m))

end Outcome

/-- What a job reads and writes, by block. -/
structure Access where
  reads : List Nat
  writes : List Nat

def Disjoint (a b : List Nat) : Prop := ∀ x, x ∈ a → x ∉ b

/-- `W(A) ∩ (R(B) ∪ W(B)) = ∅`, and the same the other way. -/
def Independent (a b : Access) : Prop :=
  Disjoint a.writes (b.reads ++ b.writes) ∧ Disjoint b.writes (a.reads ++ a.writes)

theorem independent_comm {a b : Access} (h : Independent a b) : Independent b a :=
  ⟨h.2, h.1⟩

/-- Jobs that write nothing are independent, whatever they read. -/
theorem read_only_independent (a b : Access) (ha : a.writes = []) (hb : b.writes = []) :
    Independent a b := by
  constructor
  · intro x hx; simp [ha] at hx
  · intro x hx; simp [hb] at hx

/-- Jobs that touch only their own, different blocks are independent. -/
theorem own_block_independent {i j : Nat} (h : i ≠ j) :
    Independent ⟨[i], [i]⟩ ⟨[j], [j]⟩ := by
  constructor
  · intro x hx; simp at hx; subst hx; simpa using h
  · intro x hx; simp at hx; subst hx; simpa using h.symm

/-- A candidate, by block. -/
def update (s : Nat → Nat) (i v : Nat) : Nat → Nat :=
  fun k => if k = i then v else s k

/-- Writes to different blocks compose in either order, so captured order only makes the result
    deterministic: it doesn't change it. -/
theorem update_comm (s : Nat → Nat) {i j : Nat} (v w : Nat) (h : i ≠ j) :
    update (update s i v) j w = update (update s j w) i v := by
  funext k
  simp only [update]
  by_cases hi : k = i
  · subst hi; simp [h]
  · simp [hi]

end Script

end PatchWork
