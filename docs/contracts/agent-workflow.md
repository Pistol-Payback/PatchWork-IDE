# Contract: Agent workflow

How AI agents (Claude Code, Codex, others) work in this repo. Normative.

## Before changing code

0. Orient in the Work Space (ADR 0007): `patchwork workspace` lists the project's primary roots
   and the read-only reference roots; `patchwork search <text>` finds paths and lines across all
   of them (`--role primary` for the project only, `--role reference` for prior art).
1. Find the owning System: `patchwork children` → `patchwork children <id>` until the file's
   System is found (match its `paths` field), or read `architecture/workspace.acf`.
2. List its Endpoints and Stitches: `patchwork links <system>` (`endpoints` out; Stitches that
   join it in, through `systems`). A change to an **Endpoint**'s signature or behaviour affects
   every System on the other side of a Stitch that references it — treat it as an API change.
3. Read the contracts on that System/Stitch (`architecture/contracts/`).
4. Once `patchwork impact` exists, run it on the symbol and keep its `unknowns` in mind.

## While changing code

- Changing a boundary (new crate, moved module, new cross-System call) means updating
  `architecture/workspace.acf` in the same change, then `patchwork check`.
- Changing a rule in `docs/contracts/` means updating its Rust mirror and Lean model in the
  same change, or recording the gap in `docs/roadmap.md`.
- New invariants get a Lean statement first when feasible (`skills: lean-proofs`).
- **Reviews are pinned to a commit.** A review brief names the commit it reviews; the
  implementing session does not merge into that branch until the review lands, so the reviewer
  and the author read the same tree.
- **Research documents say what they are.** A research report in `docs/design/` opens with its
  status (research, not authority) and the ADR or contract that adopted or superseded it; the
  contracts and accepted ADRs stay the only authority.
- Greenfield until production (AGENTS rule 10): change formats, file layouts and APIs directly,
  with every caller and data file in the same change; add no compatibility shims, migrations or
  readers for retired forms. Existing ones may be removed when touched.

## Before finishing

Run `scripts/check.ps1` (Windows) or `scripts/check.sh`. It runs fmt, clippy, cargo tests,
`patchwork check`, `lake build` and the Bend kernels. Report failures verbatim; do not
weaken a check to make it pass.

## Delegation

- Read-heavy surveys (many files, external repos) → subagent; keep the conclusion.
- Do not hand an agent your hypothesis to confirm; give it the code and the question.
