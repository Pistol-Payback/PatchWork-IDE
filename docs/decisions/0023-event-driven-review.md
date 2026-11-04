# ADR 0023: Opt-in event-driven review

- **Status:** decision 9, the Ready button, is accepted (owner, 2026-11-04), and it's how this starts. The other
  decisions stay proposed for the owner's review (2026-11-03), and won't be built until they're accepted and the task
  evaluations ([agent-evaluation](../design/agent-evaluation.md)) pass. Nothing here is built yet.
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

**9. The person says when: the Ready button (accepted).** A person communicates through the ACF, and only they know
when a batch of edits is finished. So the first event isn't a save: it's a request they send, and an agent answers
that.

- **The button.** The top bar shows how many proposals are pending. **Ready** sends them for review, with an optional
  note saying what's wanted. It's enabled when something's pending or a note is written, so a person can also just ask.
- **A durable review request.** A `review.requested` event is written to the edits ACF, in the same causal stream as
  revisions and events, so `influence:list`'s cursor delivers it and it travels with the Work Space. It records:
  - who sent it, established by the desktop's caller token: an agent can't forge a person's request
  - the exact proposals and revisions it covers: everything pending that no earlier request covered
  - the note, and the file or System scope when it was sent from one

  A request survives with no agent listening. The next session reads it from its cursor, so nothing is lost.
- **A waiting function.** `influence:wait` (`since`, `kinds`, `file`, `system`, `seconds`; effects `read`) blocks until a
  matching event exists or its bound passes, then prints one envelope (rule 7): `{ events, next, timedOut }`. `kinds`
  defaults to `review.requested`, and takes any kind in decision 1 as those are built. The wait is bounded, at most 10
  minutes a call, and an agent's loop calls it again. It reads committed state, so a restart loses nothing.
- **Reaching an agent.** An MCP notification doesn't start a model turn, so a session waits deliberately: Claude Code's
  `Monitor` watches a loop over `influence:wait`, and a click re-invokes it. A client without that polls the same
  function. The function is the contract, and each client's adapter stays its own.
- **Closing the loop.** The first agent to take a request records `review.taken`, naming its session, and its answers
  are comments on the proposals, naming the request (decision 3's causation). `review.answered` ends it. The button
  shows the state: pending, sent, taken by a session, answered. A second window sees it's taken and stays quiet, which
  is decision 4's lease in its simplest form, and enough for a click a person made.
- **What this doesn't do.** It wakes a session that's open and waiting. Starting one from nothing would mean the IDE
  launching an agent, which is a separate decision.

A manual request also does most of decision 5's and 7's work: a person's click is the debounce, and nothing reacts to
half-finished edits. Automatic per-save events can follow if they're wanted.

## Order

1. **Fix the filter gap.** `influence:list` passes every proposal to `changes`, whatever its `file` and `author` say, so a
   scoped watcher sees other files' changes (`pw_host::influence`). Its `changes` must honour its filters, and a test
   holds that, with a cursor taken under one filter staying valid.
2. **`review.requested`, `review.taken` and `review.answered`** in the edits ACF and `pw_store::influence`, with their
   rules, and the desktop caller's establishment checked for a request.
3. **`influence:wait`,** registered with the other `influence:*` functions, so scripts, the CLI and MCP all reach it.
4. **The Ready button** in the top bar, with its states and note.
5. **The agent's side:** the `acf` skill and agent-workflow say how a session waits and answers, with the `Monitor` loop.

Contracts move with each step: [workspace-store](../contracts/workspace-store.md#influence-proposals-adr-0022-built-pw_storeinfluence),
[ui-workspace](../contracts/ui-workspace.md) and [cli](../contracts/cli.md).

## Before the rest is built

- Steps 1 to 5 above are in, and in use.
- The evaluations in agent-evaluation pass, and measure whether a quiet agent misses real problems.
- Add to them: restart after a comment is published but before it is acknowledged, two watchers on one
  save, a revision arriving during analysis.

## Open questions

1. Where the lease lives: the edits ACF travels with the Work Space, so a lease there is visible across
   clones, but it adds churn. The receipts sibling is quieter, but it isn't transactional with the
   proposal.
2. Which other events the desktop surfaces to the person as they happen, and which only in the proposal.
3. Default quiet hours and rate, per Work Space or per person.
