# ADR 0037 — One owner for every item

- **Status:** accepted (owner, 2026-11-06). Built, and verified on Modfolio.
- **Date:** 2026-11-06
- **Builds on:** [ADR 0009](0009-rust-pack-and-e1-islands.md) (item selectors), [ADR 0021](0021-fact-store.md) (fact
  reads), [ADR 0024](0024-code-structure-is-derived.md) (derived structure, authored intent) and
  [ADR 0036](0036-full-stack-work-spaces.md) (full-stack Work Spaces).

## Context

Modfolio's Supabase schema is one dump: 667 tables and 1,977 functions in a handful of `.sql` files. Its schemas don't
mark its boundaries, since `public` alone spans most of the product. So it was split into 34 domains, each a sub-System
of Supabase, with about 2,640 item selectors claiming their tables and functions. Those are the right blocks, and a
prototype showed it: with the claims on, `check` reports 7 findings, as many as Modfolio had before the split.

It still can't be used, for three reasons:

1. **PatchWork has two owners.** `membership` gives each item an owner, and selectors take part. Fact reads
   (`patchwork:entities`, `patchwork:references`, `system`, `reach`) give a row its file's owner, by globs, with `#item`
   dropped. `owners_of` says so on purpose: per-hit membership would be the slow open again. So the 34 domains tie for
   the dump, and entering any of them draws the whole database.
2. **Cost grows with claims × items.** `membership` tries every selector on every item, about 95 million tries here,
   each splitting strings. It was still running after six minutes of CPU when it was stopped. A scoped read tries every
   claim on every file: entering Supabase takes 116 s with the claims and 5 s without.
3. **Cost grows with Endpoints × references.** Without any selector `check` takes 204 s, 187 s of it in two loops: one
   rebuilds a System's tree for each call, the other rescans every reference for each Endpoint of each Stitch.

The shape isn't peculiar to a database. Any file holding several Systems' items meets the first reason; a database dump
just holds all of them at once. Splitting the dump by domain would avoid selectors here, but it would duplicate generated
SQL and leave the two owners in place.

## Decisions

1. **An item has one owner, answered in one place.** It is the System of the most specific item selector covering the
   item, else its file's owner. A part (`code.part`) has its parent's owner. Selectors tying for the top leave the item
   with no one owner: reported as an overlap, as today, and a row then carries `owners`. A new `pw_isolate::code::Claims`,
   compiled from an ACF's `paths`, is the only implementation. `membership` and every fact read ask it, so they can't
   disagree.
2. **A fact row's `owner` is its item's.** `patchwork:entities` and `patchwork:references` report it, and `system` and
   `reach` scope by it, so a read of a System holds the items it and its children own, whichever files they're in. A
   reference belongs to the item it starts in, or to its file's owner when it starts outside any item. This needs only
   the facts and the claims, both already in hand at a read, and no references, so the cost `owners_of` avoided isn't
   paid.
3. **A file's owner comes from globs alone.** An item selector carves one item out of a file and never claims the file,
   so `file#item` is no longer read as a claim on `file`.
4. **What is about a file stays about a file.** A text search hit, an influence's file and an evidence locator are
   places, so they keep the file's owner. `system` on `patchwork:search` therefore doesn't find text in a shared file for
   a System claiming only items of it. See *Stopgaps*.
5. **Cost doesn't depend on how many claims there are.** Thousands of claims are ordinary. `Claims` compiles each glob
   once, answers a file once, and finds an item's selectors by looking up the segments of its path, so one item costs
   the depth of its path. A qualified selector needs the path alone, and a `glob#item` one tests its glob only once its
   item has matched. No code path may try each claim on each item.
6. **`membership` indexes before it loops.** A System's tree is built once per System, and Endpoints, symbols and
   references are looked up by key. Nothing rescans the facts per Endpoint or per Stitch.
7. **A qualified claim names no file and no language: `item:sql::public::users`.** It is the item's path as the pack
   gives it, as link targets are ([ADR 0036](0036-full-stack-work-spaces.md) decision 8), so a new snapshot in a new
   folder doesn't touch it. `item` joins `SELECTOR_PREFIXES`. `rust:` stays, with the same meaning.
8. **A level doesn't draw a module holding nothing of its own.** Supabase owns its `sql.schema` items, since no domain
   does, but once domains own the tables those schemas are empty at Supabase's level. An item tagged `code.module` with
   nothing of this System's under it isn't drawn. A domain's tables, whose schema it doesn't own, sit at its own level.
9. **Domains are a stack's config, and their claims are derived.** `stack.config.json` gains domains on a tier: rules for
   which tables and functions belong where, and the groups they sit in. `pw-web-map` applies them, so mapping again keeps
   them, and a rule set that leaves a table out fails the map. The rules are the authored intent
   ([ADR 0024](0024-code-structure-is-derived.md)). The ACF's claims are generated from them, as exact `item:` claims,
   because a function's domain can come from what it uses, which no pattern states. Modfolio's
   `scripts/patchwork_map_stack.mjs` and `architecture/database-domains.json` move into this and go away.

## Order

Each step lands by itself, in this order:

1. `membership` indexes (decision 6), proved by `check` giving the same report before and after, built from one commit.
2. `Claims` in `membership` (decisions 1, 3 and 5).
3. Fact reads ask `Claims` (decision 2), then the renderer's level (decision 8).
4. `item:` (decision 7).
5. Domains in `patchwork-web` (decision 9), with its README.
6. Modfolio mapped with domains and verified, below.

## Verification

On Modfolio, with its domains and claims on:

- `check` reports no more findings than the 7 it reported before the split, in about 10 s. Built: 7 findings in 6.6 s.
- Entering a domain draws its tables and functions and nothing else's. No item is held by two domains. Built: all 34
  domains, about 3.5 s each from a cold process.
- Entering Supabase draws its groups and no schema, in about the 5 s it takes without claims. Built: 5.0 s.
- The window stays usable while it opens the map and enters both levels. Built: it opens at once and maps in the
  background, and entering a level holds the view for 2.4 to 3.8 s, the read the renderer contract says blocks it.

## Stopgaps

- A text search scoped to a domain misses a shared file (decision 4). A hit could take the owner of the item at its line,
  but search doesn't open the facts today.
- `reach` stays at System level: it adds what Stitches join, not what an item's own Stitch reaches.

## Consequences

- `owner` on a fact row changes meaning for an item carved out of its file. Nothing in a Work Space without item
  selectors changes.
- `owners_of` stays for files only, and its comment no longer needs to warn about items.
- A level's read stops relying on a file's owner, so the renderer's filter on `owner` starts telling sub-Systems apart
  within one file, as it already claims to.
- Reads compile `Claims` once per read. If that shows up in a page's cost, a resident process can keep it, as it would
  keep decoded segments.
