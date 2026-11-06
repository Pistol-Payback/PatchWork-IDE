# ADR 0041 — Jump To

- **Status:** accepted (owner, 2026-11-06). Built, and seen on Modfolio.
- **Date:** 2026-11-06
- **Builds on:** [ADR 0040](0040-render-drawer-and-tools.md) (one item alone).

## Context

A level shows what its scope holds. Following a subroutine to what it affects means leaving that scope, and nothing did. Reading
code has an answer to this: jump to definition, which takes you to the thing itself, and Back brings you home.

## Decisions

1. **Any code node can be jumped to.** Right-clicking one offers **Jump To**. The view says which ids offer it through
   `ViewInfo.jumps`.
2. **A jump is a level.** The IDE goes to the focus `jump:<id>`, so its history, Back and the place a session keeps all work as they
   do for any level. What a jump means is the view's.
3. **A jump shows all of a node's connections, not just its scope's.** The item alone, read from its whole server: for a table what
   ADR 0040 shows, and for a function or anything else everything that calls or uses it to the left, and everything it calls
   or uses to the right, a column standing for its table.
4. **Connections leave the server as Systems.** What reaches it from outside, and what it reaches on another server through an
   Endpoint, each show as one System with a count. Double-clicking one enters it.
5. **Double-clicking inside a jump is another jump,** so following connections takes one gesture, and Back retraces them.
6. **The tables list and Show all use the same path.** A row jumps, and Show all goes back to the level the jumps started from.

## Consequences

- A jump needs its server's code, about 3.5 s the first time on Modfolio and held after that.
- The toolbar's Back now steps through jumps, one per click.
- A reference another server's pack can't resolve to an Endpoint isn't shown.
