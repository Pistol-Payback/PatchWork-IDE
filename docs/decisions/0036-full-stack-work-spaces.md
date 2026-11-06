# ADR 0036 — Full-stack Work Spaces

- **Status:** accepted (owner, 2026-11-05). Built at the syntax tier.
- **Date:** 2026-11-05
- **Builds on:** [ADR 0006](0006-language-packs.md) (language packs), [ADR 0014](0014-placement-vs-ownership.md) (placement
  and ownership), [ADR 0024](0024-code-structure-is-derived.md) (derived structure, authored intent) and
  [ADR 0027](0027-one-repository-per-plugin.md) (one repository per plugin).

## Context

PatchWork maps Rust repositories. The owner needs it to load a web stack, HTML, CSS, Svelte, TypeScript and Postgres, and
show it at a glance: first the servers involved, then the Systems inside each one, with Postgres and the front end in
detail and the way the front end reaches the back end in sight. The CDN needs no detail.

The ACF already has most of this. Systems nest, a Stitch between two deep sub-Systems is lifted to the levels above it,
and a System's level reads a pack's facts by tag, so any language's code draws. The gaps are a vocabulary for what runs
where, parsers for the languages, and something that can see both sides of a crossing between languages.

## Decisions

1. **A server is a System.** The top level of a stack's ACF is `architecture.system` blocks with templates: Client, CDN,
   Server and Database. No block type is added, because everything that reads a System must keep reading these. The same
   goes for a connection (a Stitch) and a route (an Endpoint).
2. **Which server a file runs on is ownership.** `paths` says so, and the most specific glob wins, so one source tree can
   split between servers: in SvelteKit, `+page.server.ts` and `lib/server/**` go to Server and the rest to Client.
3. **The top level is authored.** Code can't say what's deployed, and [ADR 0024](0024-code-structure-is-derived.md) leaves
   Systems and Stitches authored. A System with no code, such as a CDN, is an `unclaimedSystems` entry, not a violation.
4. **Five plugins, each its own repository:**

   | Plugin | Owns | Masters |
   |---|---|---|
   | `patchwork-typescript` | `ts.*` templates, modules, imports, `package.json` units | |
   | `patchwork-svelte` | Components, props, stores, SvelteKit routes | `patchwork-typescript`: a `<script>` is TypeScript |
   | `patchwork-sql` | Tables, columns, foreign keys, views, functions, as templates over `code.*`, and the model a dialect's parser fills | |
   | `patchwork-postgres` | Postgres's own parser, through `pg_query`, `pg.*` templates (policies, triggers, enums) and the schema snapshot script. Not a language pack | `patchwork-sql` |
   | `patchwork-web` | The stack's templates, its render profile, the combined pack and the links between layers | The four above, once they exist |

   `patchwork-web` exists because none of the others can see both sides of a link: `fetch('/api/users')` to a route, or a
   query to a table.
5. **One combined pack until the host routes.** [`pw_index::pack`](../../crates/pw-index/src/pack.rs) has one pack per
   process, and routing by file reaches generations, pack identity and the fact catalogue. So the language plugins start
   as library crates plus templates, and `patchwork-web` ships the one program, linking them and answering one `cut`.
   Each plugin gets its own program when routing lands. Routing then needs a link step, since one `cut` is what gives the
   links both sides today. A pack marked `onRequest` runs only in a Work Space that names it with `languagePack`, so
   PatchWork's own Work Space keeps the Rust pack. Packs share `pw-pack-model`, the protocol's types.
6. **A stack's Work Space lives beside its repositories, not in them.** The definition and the ACF stay in a folder of
   their own, and the repositories are roots. Derived data goes to the home root's `.patchwork`, so each repository
   excludes it in `.git/info/exclude`: nothing tracked changes in a repository that isn't ours.
7. **Supabase is a Database with more ways in.** Its schema is `supabase/migrations`, its policies are `pg.*` blocks, and
   Auth, Storage and edge functions are its sub-Systems. A browser can reach tables through it, so a stack has a Client to
   Database Stitch as well as the API's. `supabase.from('users')` and `.rpc('name')` name their target, so that link is
   read from the call and isn't a pattern over SQL text.

8. **A link's target names no root.** `route::/api/users/*` and `sql::public::users` hold no file or repository, and one
   `cut` reads one root, so a call in one repository resolves to a route or table in another when the facts are joined.
9. **Facts become an ACF through a config.** `stack.config.json` says which globs are which server, and `pw-web-map` writes
   the Systems, Stitches and Endpoints as the ACF's JSON projection. It reads the same crates as the pack, so it needs no
   host. Running it again replaces the ACF.

## Stopgaps

These hold until the work they name is done, and each is marked where it appears:

- SQL found in a string by pattern is unproved, as `byName` is ([blast radius](../design/blast-radius-precision.md)).
- Endpoints are written by a script until derived Endpoints land (ADR 0024 decision 4).
- Stitches found from links are a draft for a person to accept. A generated Stitch states what exists, not what's allowed.
- A package outside the Work Space goes unclaimed for npm: `external.mapped` reads `cargo:` packages only.

## Consequences

- A reference out of a System isn't drawn at the code levels ([renderer](../contracts/renderer.md#the-code-levels)), so what
  crosses between servers shows as Stitches and Endpoints.
- Islands, closure, the semantic tier and flow stay out for these languages.
