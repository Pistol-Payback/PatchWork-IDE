# Start here

PatchWork is an AI-first visual IDE. It keeps a database of your code, and an ACF: a map of your project's Systems and
how they connect. You and your AI read and edit that map instead of searching files blind.

This folder is PatchWork, complete. Nothing needs installing, and it can live anywhere.

| Path | What |
|---|---|
| `patchwork-desktop` | The IDE |
| `patchwork` | The CLI, and the MCP server your AI connects to |
| `plugins/` | Block types, language packs and renderers |
| `skills/` | How an AI uses PatchWork, for any agent |
| `docs/` | The full documentation |
| `data/` | Your settings, made on first run. It stays in this folder |

## Have your AI set it up

Open your AI agent in your project and paste this, with the real path to this folder:

> Read `<this folder>/docs/agents/setup.md` and `<this folder>/skills/patchwork-setup/SKILL.md`, then set PatchWork up for
> this project. Ask me to run anything only a person may do.

It will set up the MCP server, install the skills and build the project's first ACF. It will ask you to allow the plugins
that run native code, because that decision is yours.

## Or do it yourself

Follow `docs/agents/setup.md`. To open a project in the IDE, pass its folder:

```powershell
.\patchwork-desktop.exe C:\Work\MyProject
```

## Skills

| Skill | Use it to |
|---|---|
| `patchwork-setup` | Connect a project and an AI agent to PatchWork |
| `using-patchwork` | Call the CLI and the MCP tools, and read their answers |
| `acf-authoring` | Create a useful ACF for a project |
| `acf` | Work in a project day to day: query it, and answer a person's edits |
| `block-mapping` | Map a new kind of concept, or write a block type pack |
| `blast-radius` | Find out what a change could break |
