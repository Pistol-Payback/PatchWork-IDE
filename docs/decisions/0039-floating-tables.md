# ADR 0039 — Floating tables

- **Status:** accepted (owner, 2026-11-06). Built, and seen on Modfolio's chat domain.
- **Date:** 2026-11-06
- **Builds on:** [ADR 0038](0038-jobs-and-subroutines.md) (jobs and subroutines).

## Context

A table never operates on a table: the only thing between two is a foreign key, which is a declaration. What moves data is a
function, a trigger or a job. Yet a domain's level drew every connection at once, with tables at full strength however little
they had to do with what was selected, and a foreign key stopped at its table's edge, so nothing said which field it meant.

## Decisions

1. **Tables float.** A level of tables opens with its tables alone and draws nothing between them. Their foreign keys still
   shape the layout, so related tables sit near each other.
2. **Selecting a table opens it.** The functions working on it, directly or through a row, appear around it without moving
   anything, whether they're entry points or subroutines, and leave when the selection does. A table selected through one of
   its rows opens the same way. Selecting a function opened this way keeps the table open.
3. **What isn't connected fades, tables included.** On a level of tables a selection fades every node it doesn't connect to.
4. **A foreign key points field to field.** Selected, a key is drawn from its row to the row it references, and a table's keys
   all are when the table is selected: blue for keys leaving it, orange for keys arriving. A key to a table outside the level
   has no row here to point at, so hovering it says the target.
5. **Connections can be filtered.** `F` over the canvas cycles a level of tables through three views, said on the status line:
   on selection (decision 1), foreign keys, and everything (ADR 0038's level). Foreign keys carry their own link,
   `foreign-key`, so a view can tell them from a call.
6. **What reaches a table from outside is in Details.** Jobs and API routes are Systems, not items of this level, so they show
   as **Reached from**.

## Consequences

- A level no longer shows a table's API functions until it's selected, so ADR 0038's marks are read after a click. `F` shows
  them all at once.
- `F` is the only control so far: nothing on screen offers it.
- A function selected from the tree or Details shows on a level of tables even when no table is open.
