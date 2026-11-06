# ADR 0038 — Jobs and subroutines

- **Status:** accepted (owner, 2026-11-06). Built, and verified on Modfolio.
- **Date:** 2026-11-06
- **Builds on:** [ADR 0024](0024-code-structure-is-derived.md) (derived structure), [ADR 0036](0036-full-stack-work-spaces.md)
  (full-stack Work Spaces) and [ADR 0037](0037-one-owner-for-every-item.md) (one owner for every item).

## Context

With domains owning their code, a domain's level draws every table and every function. OAuth and agents has 20 tables and 27
functions, and most of what clutters it is functions. Postgres functions are loose: no table owns one, and a schema is only
a namespace. They run in their caller's session, so they behave as subroutines, not as things that run by themselves.

Drawing a function as an edge between tables doesn't work. Of Modfolio's 1,975 functions, 294 touch exactly two tables
directly, 789 touch fewer and 892 touch more, and a Stitch joins two Systems, which tables aren't. What does sort them is how
they're called: 320 from outside the database, 764 only by other functions, and 891 with no caller found.

What runs by itself is elsewhere. Modfolio schedules nothing with `pg_cron`. Its `vercel.json` lists 5 crons, each an API
route, so today a job reads as part of the API.

## Decisions

1. **A job is a System.** It runs on its own, with its own schedule and failure modes. `patchwork-web` gains a `web.job`
   template over `architecture.system`, tagged `web.tier` as a Client or Server is. A Stitch from a job to a domain is the
   whole interaction as one edge, and the functions it calls are that Stitch's Endpoints.
2. **Jobs come from the stack.** `pw-web-map` reads `crons` from a root's `vercel.json`, and a `jobs` list in
   `stack.config.json` adds what it can't see, such as a worker service or a `pg_cron` entry. A job claims its route's file by
   its exact path, the most specific glob, so the existing crossings give its Stitches. Each job is a sub-System of what held
   the file. Its schedule is part of its name, since a System has no field for one.
3. **A function is a job only if it runs by itself.** A `pg_cron` entry's function can be one. Every other function stays an
   item of its domain.
4. **An entry point is an Endpoint.** A level's entry points are the functions its System's Endpoints name, so the ACF says
   what crosses the boundary and no new fact is needed.
5. **A level can fold subroutines.** A profile's code rules gain `subroutine`, a tag whose items fold when they aren't entry
   points. On a level:
   - A folded item called by another item here is drawn at that caller's level. Called from several, it's drawn at each, as
     one item with one id, and revealing it goes to its first caller.
   - A folded item nothing here calls gathers under one **Other functions** node, so nothing disappears in silence.
   - Edges follow the rule for lifted edges: a helper's table use shows on the entry point that holds it.
6. **`patchwork-web` folds `sql.function`.** A domain draws its tables, its foreign keys and its entry points. A table holds the
   functions its triggers run, so entering it shows them. Other languages draw as they do today.
7. **What a function is reads at a glance.** Postgres draws no line between an API call and a subroutine, so the level does,
   from the Endpoints and Stitches:

   | A function | Its chip | How it's drawn |
   |---|---|---|
   | Named by an Endpoint on a Stitch to a System outside its database | **API** | Accent fill and ring |
   | Named by an Endpoint on a Stitch to another domain | **Domain** | Accent ring |
   | Called only inside its domain | **Subroutine** | Plain and dim |
   | With no caller found | **Unknown** | Dashed |

   The chip replaces `Function`, which says nothing on a level of functions. API wins when a function is both. This holds
   wherever a function is drawn, so a folded subroutine reads as one when its caller is entered.
8. **Selecting a function shows its direction.** Functions have callers like any System: what they lack is a line to read it
   from. Selected, its calls light one colour and its callers another, and the rest of the level quiets. Details says **Calls**
   and **Called by**, and an entry point lists the Systems it's **Reached from**, since those calls start off this level.
9. **Hover shows what's hidden, with no effect on layout.** A function lists what's folded inside it beside itself, and a
   foreign key column, marked in its table at all times, says where it comes from.
10. **Ownership doesn't change.** Folding is drawing. `check`, claims, Stitches and fact reads see every function, and search
   and the tree still find a folded one.

## Order

1. Chips and marks for what a function is (decision 7), which helps before anything folds.
2. `web.job`, `jobs` and `crons` in `pw-web-map`.
3. `subroutine` in the profile schema and the code levels.
4. A table holds what its triggers run.
5. Modfolio remapped and verified, below.

## Verification

On Modfolio:

- Its 5 crons draw as jobs under the server, each with Stitches to the domains it reaches.
- `check` reports no more than today's 7 findings.
- OAuth and agents draws its 20 tables, its entry points and at most one Other functions node.
- In licensing, the 12 functions the API calls read as API and the 11 other domains call read as Domain, with no others marked.
- Every function is still reachable from a level, and selecting a Endpoint's symbol still lands on it.

## Open

- Whether foreign keys alone read well between tables. If they don't, a level can draw a faint edge for tables an entry point
  shares.
- Which of the 891 functions with no caller are trigger functions, and which are calls the pack can't resolve. Those stay in
  Other functions until something better is known.

## Consequences

- A job's route leaves the API's level for the job's. Its file is still part of the API's code, as a sub-System's is.
- A job's Stitches are what its own file uses. What it reaches through a shared worker module stays on that module's Stitch.
- A cycle of subroutines has no entry: it sits in Other functions.
- A reader of a level no longer sees every function at once. Block Details lists what a table's functions are, so that
  question keeps an answer.
