# ADR 0040 — The render drawer and toolbar tools

- **Status:** accepted (owner, 2026-11-06). Built, and seen on Modfolio.
- **Date:** 2026-11-06
- **Builds on:** [ADR 0039](0039-floating-tables.md) (floating tables).
- **Changes:** ADR 0039 decisions 1 and 2 stay as the level's picture. Reading one table now goes through the drawer.

## Context

Even floating, a domain with dozens of tables is a lot to read at once, and Modfolio's `public` schema alone has 357. Supabase's
own table editor shows the shape that works: a list down the side, and one table at a time beside it.

## Decisions

1. **The IDE provides a drawer.** An overlay over the left panel that leaves the tab rail clear, with a title, a search box, rows
   and an X in its top right corner. Any render plugin can fill it, through a new panel, `PanelRequest::Drawer` and
   `Panel::Drawer`, which the IDE asks for like the tree.
2. **A render plugin adds toolbar tools.** `ViewInfo.tools` lists them. A tool says its `id`, its `label`, whether it's `active`, and
   whether it opens the `drawer`. A click sends `Command { name: "tool", id }`, and the IDE toggles the drawer for a tool that
   opens it.
3. **A plugin can control the drawer.** `Update.drawer` opens or closes it. A row click sends `Command { name: "drawer-row", id }`.
   Closing sends `Command { name: "drawer-closed" }`, so a plugin's tool stays true.
4. **Switching rail tabs closes it,** and so does the X.
5. **The ACF render plugin lists the scope's tables.** A **Tables** tool on any System under a level with code rules lists every
   table the focused System or group holds, children included, so Supabase's level lists them all.
6. **Clicking a table isolates it.** The render window shows that table alone, whichever domain it's in, with only what connects
   to it. Left is what acts on it: functions that use it, tables with keys into it, and outside Systems such as the API or a
   job, each as one node. Right is what it acts on: tables it keys into and functions its triggers run. Its foreign keys run field
   to field. Going down the list swaps the table in place, and a **Show all** tool returns to the level.

## Consequences

- `ABI_VERSION` goes to 10, since an old plugin can't decode the new panel request and every plugin is rebuilt with the host.
- The first open of **Tables** reads the whole server's code, about 3.5 s on Modfolio, and keeps it. A table's outside callers
  are one more read each time one is isolated.
- A row or a function is selected here, not entered: the isolated view has one level.
