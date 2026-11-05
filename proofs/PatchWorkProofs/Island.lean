/-!
# Island marks: every file of an island lands by its mark (ADR 0026)

`crates/pw-run/src/tree.rs` mirrors this: `landing` is `pw_run::tree::landing`, and `descend` is how
`make` reads an entry through an outer island's record. A file carried into an island must never
come back as a new copy, at that depth or any other, so where it can go is a fact of its entry, and
the tree path it sits at isn't an input to `landing` at all.

Modelled: where one file goes, and what nesting keeps. Not modelled: the bytes (`clone.provenance-exact`
is exact-byte equality, tested in Rust) and a landing's merge, which step 5 builds.
-/

namespace Island

inductive Mark where
  | own
  | carried
  | cut
  | island
  deriving DecidableEq, Repr

structure Origin where
  root : String
  path : String
  deriving DecidableEq, Repr

structure Entry where
  mark : Mark
  origin : Option Origin
  deriving DecidableEq, Repr

inductive Landing where
  | nothing
  | merge (o : Origin)
  | byBlock (o : Origin)
  | refused
  deriving DecidableEq, Repr

/-- What a landing does with a file: its entry, if it has one, and whether it changed. -/
def landing : Option Entry → Bool → Landing
  | none, _ => .refused
  | some ⟨.island, _⟩, _ => .nothing
  | some _, false => .nothing
  | some ⟨.cut, some o⟩, true => .byBlock o
  | some ⟨_, some o⟩, true => .merge o
  | some ⟨_, none⟩, true => .refused

/-- Nothing unmarked lands. -/
theorem unmarked_refused (c : Bool) : landing none c = .refused := rfl

/-- What's made for an island never lands, changed or not. -/
theorem island_never_lands (o : Option Origin) (c : Bool) :
    landing (some ⟨.island, o⟩) c = .nothing := rfl

/-- An unchanged file lands nowhere. -/
theorem unchanged_lands_nothing (e : Entry) : landing (some e) false = .nothing := by
  rcases e with ⟨m, o⟩
  cases m <;> rfl

/-- A file lands only at the origin its entry names: there's no other place it could go. -/
theorem lands_only_at_origin (e : Entry) (c : Bool) (o : Origin)
    (h : landing (some e) c = .merge o ∨ landing (some e) c = .byBlock o) :
    e.origin = some o := by
  rcases e with ⟨m, x⟩
  cases c <;> cases m <;> cases x <;> simp_all [landing]

/-- A file's entry in an island made inside another: `planned` as this level sees it, and `outer`
    as the level above recorded it. The outermost origin stays, and an island file stays one. -/
def descend (outer : Option Entry) (planned : Entry) : Entry :=
  match outer with
  | none => planned
  | some o =>
    { mark := if o.mark = .island then .island else planned.mark
      origin := o.origin.or planned.origin }

/-- Nesting keeps the outer origin. -/
theorem descend_keeps_origin (o : Entry) (p : Entry) (x : Origin) (h : o.origin = some x) :
    (descend (some o) p).origin = some x := by
  simp [descend, h]

/-- Nesting never turns an island file into one that lands. -/
theorem descend_keeps_island (o p : Entry) (h : o.mark = .island) :
    (descend (some o) p).mark = .island := by
  simp [descend, h]

/-- Through any number of levels, a file with an origin keeps the first one: depth changes nothing,
    so landing up through the levels ends at one place. -/
theorem nested_keeps_origin (levels : List Entry) (e : Entry) (x : Origin)
    (h : e.origin = some x) :
    (levels.foldl (fun acc p => descend (some acc) p) e).origin = some x := by
  induction levels generalizing e with
  | nil => simpa using h
  | cons p ps ih =>
    exact ih (descend (some e) p) (descend_keeps_origin e p x h)

/-- So however deep it's carried, a changed file with an origin lands at that one origin. -/
theorem nested_lands_at_origin (levels : List Entry) (e : Entry) (x : Origin)
    (h : e.origin = some x) (o : Origin)
    (l : landing (some (levels.foldl (fun acc p => descend (some acc) p) e)) true = .merge o) :
    o = x := by
  have := lands_only_at_origin _ true o (Or.inl l)
  rw [nested_keeps_origin levels e x h] at this
  exact (Option.some.inj this).symm

end Island
