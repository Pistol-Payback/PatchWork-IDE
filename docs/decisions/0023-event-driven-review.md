# ADR 0023: Opt-in event-driven review

- **Status:** proposed, for the owner's review (2026-11-03). Nothing here is built, and nothing will
  be until this is accepted and the task evaluations
  ([agent-evaluation](../design/agent-evaluation.md)) pass.
- **Builds on:** ADR 0022 (influence edits), ADR 0017 (the master registry's events), the workflow in
  [agent-workflow](../contracts/agent-workflow.md).

## Context

The owner wants agents that can watch a person's saves and respond: ask why, offer advice or
clarification, and recognise a genuine improvement. The hard part is not delivering an event. It is
knowing when to speak, not saying the same thing twice, and never treating a person's edit as
something an agent gets to overrule.

Today a window learns about a proposal only by polling `influence:list`. That cursor is causal and
reports gaps, which is a good base, but its file and author filters scope the proposal rows and not
its `changes`, so a watcher can't rely on them (`crates/pw-host/src/influence.rs`).

## Decisions (proposed)

**1. Distinct events.** `proposal.saved`, `proposal.revised`, `file.saved`, `proposal.applied`,
`file.changed-outside`, `evidence.stale`. A proposal save changes intent, not canonical facts: it
never invalidates the catalogue or starts a build as though Apply had happened.

**2. Polling first, push later.** A replayable polling interface comes first, because every client
can use it. Push adapters follow per client, only where verified. The IDE or a client adapter owns the
watcher's lifecycle: an MCP notification doesn't guarantee a model turn.

**3. Delivery.**
- **Durable replay** from committed state, with bounded retention and explicit gaps.
- **Scoped subscriptions:** Work Space or worktree, targets, event kinds, and an epoch in the cursor.
- **At-least-once with idempotent actions:** acknowledged after the comment or result is recorded, so
  a retry can't duplicate it.
- **Causation and origin:** each response names the save, proposal revision, actor, session and the
  event that triggered it.

**4. One reviewer per job.** The assignment is a **lease with a bound**, held in the edits ACF or the
receipts sibling, not a convention, so open windows don't all comment on one save.

**5. Supersession.** Rapid revisions coalesce. Analysis that a newer revision has overtaken is
discarded or refreshed before anything is published.

**6. A reviewer's profile is intent only,** so through its MCP surface it can't write a canonical
file, by construction. The boundary is that surface plus the hook, as in agent-workflow: a reviewer
with a shell isn't sandboxed by this.

**7. Restraint is a budget.** Work, comments, queued events and background resources are all bounded,
with cancellation. Quiet hours and a per-Work Space rate are settings, not a mood.

**8. Response policy.**

| Situation | Agent behaviour |
|---|---|
| Clear improvement consistent with requirements | Record understanding; usually stay quiet |
| Ambiguity that materially changes implementation | One specific question on the exact revision |
| Conflict with an accepted contract | Show the conflict and its consequences; settle which should change |
| Concrete defect or regression | Explain the evidence; offer a separate corrective proposal |
| User revises during analysis | Refresh or cancel the stale response |
| An agent's own comment, or routine metadata | No response |

**"Accepted" is the agent's assessment.** It is never proof, automatic Apply, or authority over the
person. The person's proposal is preserved, and an alternative is a linked proposal. A decline
explains a problem and is not a permanent veto. An unclear proposal stays unresolved rather than being
forced into acceptance or rejection.

## Before it's built

- `influence:list`'s `changes` honour its filters.
- The evaluations in agent-evaluation pass, and measure whether a quiet agent misses real problems.
- Add to them: restart after a comment is published but before it is acknowledged, two watchers on one
  save, a revision arriving during analysis.

## Open questions

1. Where the lease lives: the edits ACF travels with the Work Space, so a lease there is visible across
   clones, but it adds churn. The receipts sibling is quieter, but it isn't transactional with the
   proposal.
2. Which events the desktop surfaces to the person as they happen, and which only in the proposal.
3. Default quiet hours and rate, per Work Space or per person.
