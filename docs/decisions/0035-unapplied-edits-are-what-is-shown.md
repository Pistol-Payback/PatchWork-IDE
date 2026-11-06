# ADR 0035 — What's shown is the file with its unapplied edits

- **Status:** accepted (owner, 2026-11-05).
- **Date:** 2026-11-05
- **Builds on:** [ADR 0022](0022-influence-edits.md) (Save records, Apply writes) and
  [ADR 0033](0033-shared-document-memory.md) (renderers read the host's memory).

## Context

A person edits a file and expects to see that edit. With influence editing, Save records a proposal and leaves the real
file alone, so the graph kept showing the file as if nothing had happened. A script's result waiting on Apply was just
as invisible. The edits file also showed up in the IDE beside the files people work on.

The owner's model is a working copy, as with a `.git` branch: a person edits a file and takes it to be the live one. Save
lets agents see the edit as influence. Apply makes it real.

## Decisions

1. **A renderer shows the file with its unapplied edits.** That's the person's own pending `acf` proposals on the file,
   in order, over a run's candidate if one is waiting on Apply. With neither, it's the file.
2. **Only a renderer's reads see this.** `doc_open` gives the shown snapshot to a push or a panel, and the real document
   to everything else: functions, validation, edits, saves, builds and the fact catalogue. A function a renderer calls
   reads the real document too, so an unapplied edit can't reach anything that writes.
3. **The desktop's own views of real state stay real.** Testing, islands, runs and crossings read the applied document.
4. **There's no mode.** No toggle and no banner: a person sees their file. Apply writes it and Discard or a rejected
   proposal removes the edit, and the picture follows.
5. **Others' proposals aren't shown as if they were the file.** They stay marked, as ADR 0022 has them.
6. **A run in progress isn't shown.** Its jobs work on private candidates at once, so there's no single state to show
   until it finishes. A run in another process isn't either.
7. **The edits file is storage, not a document.** The IDE never lists it. It stays where it is and stays in version
   control, because that's how edits travel.

## Consequences

- One shown snapshot per process, replaced as edits change, so it's bounded.
- No ABI change: the graph reloads in place on `Push::Changed`, as it does for any change to its file.
- A block that exists only in an unapplied edit is drawn, but the desktop's views of real state don't know it.
- Overlapping proposals compose in order for showing only. They're still never merged (ADR 0022).
