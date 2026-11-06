# ADR 0036 — Full-stack Work Spaces

- **Status:** accepted (owner, 2026-11-05). Stage 0 is built; the plugins below `patchwork-web` aren't.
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
   | `patchwork-sql` | Tables, columns, foreign keys, views, functions, as templates over `code.*` | |
   | `patchwork-postgres` | `pg.*` templates (policies, triggers, enums) and the schema snapshot function. Not a language pack | `patchwork-sql` |
   | `patchwork-web` | The stack's templates, its render profile, the combined pack and the links between layers | The four above, once they exist |

   `patchwork-web` exists because none of the others can see both sides of a link: `fetch('/api/users')` to a route, or a
   query to a table.
5. **One combined pack until the host routes.** [`pw_index::pack`](../../crates/pw-index/src/pack.rs) has one pack per
   process, and routing by file reaches generations, pack identity and the fact catalogue. So the language plugins start
   as library crates plus templates, and `patchwork-web` ships the one program, linking them and answering one `cut`.
   Each plugin gets its own program when routing lands. Routing then needs a link step, since one `cut` is what gives the
   links both sides today.
6. **A stack's Work Space lives beside its repositories, not in them.** The definition and the ACF stay in a folder of
   their own, and the repositories are roots. Derived data goes to the home root's `.patchwork`, so each repository
   excludes it in `.git/info/exclude`: nothing tracked changes in a repository that isn't ours.
7. **Supabase is a Database with more ways in.** Its schema is `supabase/migrations`, its policies are `pg.*` blocks, and
   Auth, Storage and edge functions are its sub-Systems. A browser can reach tables through it, so a stack has a Client to
   Database Stitch as well as the API's. `supabase.from('users')` and `.rpc('name')` name their target, so that link is
   read from the call and isn't a pattern over SQL text.

## Stopgaps

These hold until the work they name is done, and each is marked where it appears:

- SQL found in a string by pattern is unproved, as `byName` is ([blast radius](../design/blast-radius-precision.md)).
- Endpoints are written by a script until derived Endpoints land (ADR 0024 decision 4).
- Stitches found from links are a draft for a person to accept. A generated Stitch states what exists, not what's allowed.
- A package outside the Work Space goes unclaimed for npm: `external.mapped` reads `cargo:` packages only.

## Consequences

- `patchwork-web` runs with only its data until the combined pack exists: the server graph can be read, and entering a
  System shows sub-Systems but no code.
- A reference out of a System isn't drawn at the code levels ([renderer](../contracts/renderer.md#the-code-levels)), so what
  crosses between servers shows as Stitches and Endpoints.
- Islands, closure, the semantic tier and flow stay out for these languages.
