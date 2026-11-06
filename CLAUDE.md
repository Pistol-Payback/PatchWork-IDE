@AGENTS.md

Claude sessions follow [docs/contracts/agent-workflow.md](docs/contracts/agent-workflow.md). Skills are shared by every agent
in `.codex/skills/`, reached on this machine through an untracked `.claude/skills` junction listed in `.git/info/exclude`. A
fresh clone must recreate the link or read `.codex/skills/` directly. See
[Agent setup](docs/contracts/agent-workflow.md#agent-setup).
