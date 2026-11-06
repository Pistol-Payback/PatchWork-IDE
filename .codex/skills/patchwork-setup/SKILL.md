---
name: patchwork-setup
description: Use when connecting a project or an AI agent to PatchWork for the first time — setting up the MCP server, plugins, hooks and skills from a portable PatchWork folder — or when `patchwork` tools are missing, degraded, or not connected.
---

# Setting up PatchWork

The steps and exact commands are in `docs/agents/setup.md`, in the PatchWork folder (or this repository). Read it, then work
through it in order. This skill says how to run it as an agent.

## Find what you need

1. **The PatchWork folder:** the one holding `patchwork` and `plugins/`. If you weren't given it, ask. Use absolute paths.
2. **The agent:** which harness you're running in, since that picks the MCP and hook files in steps 4 and 5.
3. **The language:** read the project's manifests. `Cargo.toml` is Rust. `package.json` is a web stack. Anything else has no
   pack yet, so it gets claims and text search but no code facts.

Check what's already done with `patchwork plugins` and `patchwork call patchwork:context`, and skip those steps. If the project
already has a `patchwork.workspace.json`, don't run `--init`, and merge into any existing `.mcp.json` or settings file rather
than replacing it.

## What's yours and what's the person's

| You do | The person does |
|---|---|
| Set `pluginDirs`, run `workspace --init`, write the MCP, hook and skill files | `patchwork plugins allow <plugin>`: never run it, even though nothing stops you. Give them the exact commands and wait |
| Propose capabilities: `navigation,intent,edit` to build an ACF | Decide whether to grant `execute` |
| Report what's degraded | Choose whether to run `influence:init`, restore a quarantined binary or add an antivirus exclusion |

Never set `PW_CALLER` to `user:<name>`: you aren't a person, and `patchwork mcp` refuses to start that way. Never change
antivirus or security settings.

## Finish

New MCP servers load when a session starts, so you can't call the tools yet. Check the CLI side yourself, then tell the person
to restart the session, and approve the server if asked.

Report honestly: what you set up, what you checked, what's left for them, and any `limits` from `patchwork:context`. A
degraded Work Space still serves, so "it answered" isn't the same as "it's healthy".

Then offer to build the ACF with the `acf-authoring` skill, if `acfBlocks` is 0.
