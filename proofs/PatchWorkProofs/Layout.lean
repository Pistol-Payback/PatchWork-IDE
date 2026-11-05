/-!
# Block layouts and interned strings (ADR 0030)

A block in memory is a struct: the host computes each member's offset from its type's descriptor,
parent members first. `pw_core::layout::place` is `place` here. An external holds an offset, so the
guarantee it needs is `place_prefix`: **a type's offsets are unchanged on every subtype**, whatever
the subtype adds, and whichever plugin declared it. `place_aligned` and `place_disjoint` say a
slot is aligned and that slots never overlap.

`pw_core::strings::FixedStringPool::intern` is `intern` here: a handle is an index into an
append-only list. `intern_get` says a handle reads back its string, `intern_eq_iff` that two handles
are equal exactly when their strings are (so equality is a handle compare), and `intern_keeps` that
interning never moves a handle an older generation holds.
-/

namespace PatchWork.Layout

/-- A slot's size and alignment. Alignments are positive (`SlotKind::align`). -/
structure Kind where
  size : Nat
  align : Nat
  align_pos : 0 < align

/-- The first multiple of `a` at or past `n` (`align_to`). -/
def alignTo (n a : Nat) : Nat := ((n + a - 1) / a) * a

theorem alignTo_ge (n a : Nat) (h : 0 < a) : n ≤ alignTo n a := by
  unfold alignTo
  have := Nat.div_add_mod (n + a - 1) a
  have hm := Nat.mod_lt (n + a - 1) h
  rw [Nat.mul_comm] at this
  omega

theorem alignTo_dvd (n a : Nat) : a ∣ alignTo n a := Nat.dvd_mul_left a _

/-- Offsets of `ks` laid out from `start`, and where the last one ends. -/
def place : Nat → List Kind → List Nat × Nat
  | start, [] => ([], start)
  | start, k :: ks =>
    let at' := alignTo start k.align
    let rest := place (at' + k.size) ks
    (at' :: rest.1, rest.2)

/-- Laying out a parent's members then a child's: the child continues from the parent's end. -/
theorem place_append (start : Nat) (xs ys : List Kind) :
    (place start (xs ++ ys)).1 = (place start xs).1 ++ (place (place start xs).2 ys).1 := by
  induction xs generalizing start with
  | nil => simp [place]
  | cons k ks ih => simp [place, ih]

/-- **A member's offset is the same on every subtype.** -/
theorem place_prefix (start : Nat) (xs ys : List Kind) :
    (place start xs).1 <+: (place start (xs ++ ys)).1 := by
  rw [place_append]
  exact List.prefix_append _ _

/-- Every slot ends before the layout does, and starts at or past `start`. -/
theorem place_bounds (start : Nat) (ks : List Kind) :
    start ≤ (place start ks).2 ∧ ∀ o ∈ (place start ks).1, start ≤ o := by
  induction ks generalizing start with
  | nil => simp [place]
  | cons k ks ih =>
    have hal := alignTo_ge start k.align k.align_pos
    have := ih (alignTo start k.align + k.size)
    simp only [place, List.mem_cons, forall_eq_or_imp]
    refine ⟨by omega, hal, ?_⟩
    intro o ho
    have := this.2 o ho
    omega

/-- Every offset is a multiple of its slot's alignment. -/
theorem place_aligned (start : Nat) (ks : List Kind) :
    ∀ i (h : i < ks.length) (h' : i < (place start ks).1.length),
      ks[i].align ∣ (place start ks).1[i] := by
  induction ks generalizing start with
  | nil => intro i h; simp at h
  | cons k ks ih =>
    intro i h h'
    cases i with
    | zero => simpa [place] using alignTo_dvd start k.align
    | succ i =>
      have hl : i < ks.length := by simpa using h
      have := ih (alignTo start k.align + k.size) i hl (by simpa [place] using h')
      simpa [place] using this

/-- A slot ends before any later slot starts: slots never overlap. -/
theorem place_disjoint (start : Nat) (k : Kind) (ks : List Kind) :
    ∀ o ∈ (place start (k :: ks)).1.tail,
      alignTo start k.align + k.size ≤ o := by
  intro o ho
  simp only [place, List.tail_cons] at ho
  exact (place_bounds _ ks).2 o ho

/-! ## Interning -/

/-- A pool: strings in the order they were interned. -/
abbrev Pool := List String

/-- The handle of `s`, interning it if it is new. -/
def intern (p : Pool) (s : String) : Pool × Nat :=
  if s ∈ p then (p, p.idxOf s) else (p ++ [s], p.length)

theorem intern_get (p : Pool) (s : String) :
    (intern p s).1[(intern p s).2]? = some s := by
  unfold intern
  split
  · rename_i h
    simp only
    rw [List.getElem?_eq_getElem (List.idxOf_lt_length_iff.mpr h)]
    simp [List.getElem_idxOf]
  · simp

/-- **Interning keeps what is there**: an older generation's handles still read the same. -/
theorem intern_keeps (p : Pool) (s : String) (i : Nat) (h : i < p.length) :
    (intern p s).1[i]? = p[i]? := by
  unfold intern
  split
  · rfl
  · simp [List.getElem?_append_left h]

/-- **Equality is a handle compare**: over one pool, two strings have one handle exactly when
they are one string. -/
theorem intern_eq_iff (p : Pool) (a b : String) (ha : a ∈ p) (hb : b ∈ p) :
    (intern p a).2 = (intern p b).2 ↔ a = b := by
  constructor
  · intro h
    simp only [intern, ha, hb, ite_true] at h
    have l := List.getElem_idxOf (List.idxOf_lt_length_iff.mpr ha)
    have r := List.getElem_idxOf (List.idxOf_lt_length_iff.mpr hb)
    simp only [h] at l
    exact l.symm.trans r
  · intro h; rw [h]

end PatchWork.Layout
