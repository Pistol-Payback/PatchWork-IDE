# AI traversal and query

**Status: proposed (owner direction, 2026-11-03).** How an agent goes from knowing nothing about a Work
Space to moving through it unaided. [agent-workflow](../contracts/agent-workflow.md) says which steps
an agent takes; this says how it gets its answers. Records the owner's direction and the reviews of the
first agent evaluation ([agent-evaluation](agent-evaluation.md)).

## The problem

Asked what changing `Registry::planned` breaks, an agent reached for `grep`. It wasn't missing a tool:
the route returned nothing or noise. The fact store held every call as a fact, with its text, caller and
file, and offered no way to ask for it. Text search, the fallback, was walking 60 roots.

Search and the fact store solve different problems:

| | Answers | Reads |
|---|---|---|
| `patchwork:grep`, `patchwork:search` | Where is this written? | Live files, as text |
| `patchwork:entities`, `patchwork:references` | What is this, and what refers to it? | Facts |
| The ACF, through `acf:*` and `patchwork-architecture:*` | How does it fit, and what's allowed? | Authored Systems and Stitches |

"What calls this?" is a graph question. Text search is what's left when the graph can't answer, not the
way in.

## The model: questions, until no more are needed

An agent doesn't hold a list of commands. It holds questions it can ask the database, and it asks until
it has the context to traverse the database itself.

| Question | Function |
|---|---|
| Where am I? | `patchwork:context` |
| What is this? | `patchwork:entities` `name`, `patchwork-architecture:context` |
| Who owns it? | `owner` on every row; `patchwork-architecture:context` |
| What can reach it? | `reach` on `patchwork:references` and `patchwork:search` |
| What refers to it? | `patchwork:references` `to` or `name` |
| What would changing it break? | `patchwork impact` |
| What are the rules for it, and what's left? | `patchwork-architecture:status` |
| Has anyone proposed changing it? | `influence:list` |
| Can I work on it in isolation? | `island:plan` |
| Where is this written? | `patchwork:grep`; `patchwork:search` for words and file names |
| What is this place part of? | `patchwork:trail` |

**This is an answer contract, not new tooling.** Functions stay the mechanism, and plugins add questions
by registering functions.

## What every answer carries

1. **Its state.** `answer`: `found`, `ambiguous`, `incomplete` or `empty`. Zero rows with nothing scanned
   is never a clean answer. `stale` and `unavailable` are failures, with a stable `code`.
2. **Identities.** What the next call takes: a qualified `path`, a System key, a `root`.
3. **The next questions, as exact calls.** `ask`: `{ question, function, args }`. A question appears only
   when the database can answer it for this item. An unanswerable question teaches an agent to distrust
   the list.
4. **What it can't see.** `unknowns`, `resolution` by reference kind, and `possible` kept apart from
   proven `rows`.

## Start from the System

Encapsulation is where the saving comes from: it shrinks the search before a file is read.

1. **Find the symbol.** `patchwork:entities name=planned` gives its path, root and owner.
2. **Bound it.** The owner's Stitches name the Systems that can reach it. `reach=sys.core` is those
   Systems and the owner itself, because a System's own callers cross no Stitch.
3. **Search inside that.** `patchwork:references name=… reach=sys.core`.
4. **Answer by System.** Each row names its owner, so the result is a tree, not a list of lines.

**Stitch level only, for now.** On `Registry::planned`, Stitches found all four calling Systems among 15,
while Endpoints found one, because Endpoints don't match the code and the method has none. So `reach` uses
Stitches, and says it can't see inside them. Method crossings are invisible to `check` until the language
pack resolves methods.

## Starting with no context

An agent that knows nothing and just wants text should be able to do that. `patchwork:grep` is plain grep
over the Work Space: exact text or a pattern, no System needed.

Every piece of code maps to the ACF, so a hit is a way in. `patchwork:trail` walks from the most specific
block mapping to it up to the root, with each level's notes and tags. A text hit becomes the item, its
Endpoint if it is one, its System, and the Groups above that, without searching the tree. So there are two
entrances, from the top by System and from the bottom by text, and both end in the same map.

The bottom is coarser than the code. Claims map files to Systems, so until language primitives exist as
blocks, the trail starts from the item in the facts and its claiming System, not a block for that function.

## The map, and when to stop asking

`patchwork-architecture:context` returns the map of a System and nothing more: claimed paths, Endpoints,
Stitches, specs, to-dos and pending proposals. `patchwork:entities file=` gives a file's items with spans.
With those, an agent walks the ACF and reads files directly. Each answer should leave it needing fewer
questions, and the list is an on-ramp it can leave.

`patchwork:context` is the first thing read, so it stays small: primary roots in full, reference roots as
a count, and `detail` for the rest. It names the commit the binary was built from, so a stale binary can
be told from a real answer.

## Reads and derived data

Fact reads are `Effects::Derive`: a read can publish a generation and retire an old one. They sit in the
`navigation` profile, so a "read" isn't strictly one. Only derived data under `.patchwork/` changes, never
a source or a claim. Whether derive becomes its own capability is **open**, for the owner.

## Budgets

A read's time budget covers the scan, not the opening of the catalogue: a cold open must not starve the
read it serves. The opening is reported in `notes`, and is bounded by its own file limits.

## Not settled here

- **Method resolution.** The fact store leaves every method reference unresolved. `symbols:report` shows
  `rust-analyzer scip` resolves them; publishing that as a fact layer
  ([language-packs](language-packs.md)) decides how far `rows` can replace `possible`, and whether
  Endpoints can be derived.
- **An index for text.** A System scope limits which files are read but still walks the root. Across
  reference roots, search stays slower than `grep` until it has an index.
- **Block templates.** A template supplies registry-resolved presentation and classification for an
  existing block type; the ACF keeps its base type and template identity. It's a block model change with
  a design of its own, and language primitives depend on it.
- **Output schemas on the remaining functions**, tracked as a to-do.
