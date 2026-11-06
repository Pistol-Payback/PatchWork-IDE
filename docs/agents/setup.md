# Setting up PatchWork

One page for people and AIs: how to connect a project and an AI agent to a portable PatchWork folder. It only describes what
exists today. [Agent sessions](../design/agent-sessions.md) plans a `patchwork setup` command that will do these steps for you.

The examples use PowerShell, with PatchWork in `C:\PatchWork` and your project in `C:\Work\MyProject`. On Linux, drop `.exe`.
Run this first so the commands below work as written. The skills call the binary `patchwork`, so put the folder on `PATH` as
well:

```powershell
$pw = 'C:\PatchWork\patchwork.exe'
$env:Path = "C:\PatchWork;$env:Path"
```

## 1. Load the plugins

A new copy doesn't load the `plugins` folder beside it until you name it. Name it again if you move the folder.

```powershell
& $pw call patchwork:preferences --arg pluginDirs=C:\PatchWork\plugins
& $pw plugins
```

`plugins` should list `acf-graph`, `patchwork-rust`, `patchwork-web` and the others. Until step 2 is done it reports
`renderer.plugin-known` violations and exits 1. That's expected.

## 2. Allow native code (a person does this)

Some plugins run native programs. PatchWork runs one only after a person allows its exact bytes, so **an AI must never run
these for you**. It should ask.

```powershell
& $pw plugins allow acf-graph        # the ACF renderers: always
& $pw plugins allow patchwork-rust   # for a Rust project
& $pw plugins allow patchwork-web    # for a web stack
```

Allow a plugin again after you replace it with a new build. `& $pw packs` then lists what each language pack can resolve.

## 3. Make the project a Work Space

```powershell
cd C:\Work\MyProject
& $pw workspace --init
Add-Content .gitignore '.patchwork/'
```

This writes `patchwork.workspace.json` and an empty `architecture/workspace.acf`. Commit both, along with the rest of
`architecture/`. `.patchwork/` is derived data, so it stays out of version control.

For a web stack, skip `--init`: the starter in the `acf-authoring` skill makes a Work Space beside your repositories.

## 4. Add the MCP server

`patchwork mcp` serves PatchWork's functions as tools over stdio. Use the absolute path to the binary.

**Claude Code:** `.mcp.json` in the project, then approve the server the next time you start a session.

```json
{
  "mcpServers": {
    "patchwork": {
      "command": "C:/PatchWork/patchwork.exe",
      "args": ["mcp", "--capabilities", "navigation,intent,edit"],
      "env": { "PW_CALLER": "claude-code" }
    }
  }
}
```

**Codex:** `.codex/config.toml` in a trusted project.

```toml
[mcp_servers.patchwork]
command = "C:/PatchWork/patchwork.exe"
args = ["mcp", "--capabilities", "navigation,intent,edit", "--workspace", "C:/Work/MyProject"]
startup_timeout_sec = 30
env = { PW_CALLER = "codex" }
```

**Any other MCP client:** the same command and arguments over stdio, with `--workspace` naming the project and `PW_CALLER`
set.

`PW_CALLER` is the agent's stable name, and it owns the agent's proposals. It's never a person's name: `patchwork mcp`
refuses `user:<name>`.

Capabilities decide which tools the agent gets:

| Capability | Adds |
|---|---|
| `navigation` | Reading the ACF and code facts. On by default |
| `intent` | Proposals, comments and decisions on a person's edits. On by default |
| `edit` | Changing canonical documents, such as `acf__set`. Needed to build an ACF |
| `execute` | Builds, test runs, launches and settings. Grant it only if you want the agent doing these |

Capabilities shape the MCP surface. They aren't a sandbox: an agent with a shell can still run `patchwork call`.

## 5. Add the pre-tool hook

Without this, an agent's own file tools can write over a person's pending edits. The hook stops a write to a file that has
undecided proposals.

**Claude Code:** `.claude/settings.json` in the project.

```json
{
  "hooks": {
    "PreToolUse": [
      {
        "matcher": "Edit|Write|MultiEdit|NotebookEdit",
        "hooks": [{ "type": "command", "command": "C:/PatchWork/patchwork.exe influence-hook" }]
      }
    ]
  }
}
```

A client with no hooks can't enforce this, so its agent has to run `influence:list` for a file before writing it. The hook
sees file-writing tools only, not shell commands.

## 6. Install the skills

Skills are plain documents for any agent. Copy them to where your agent looks, or tell it to read them from `skills\`.

```powershell
New-Item -ItemType Directory -Force .claude\skills | Out-Null   # .codex\skills for Codex
Copy-Item -Recurse -Force C:\PatchWork\skills\* .claude\skills\
```

Paths in a skill such as `docs/contracts/cli.md` are in the PatchWork folder, not your project. Copy the skills again after
you update PatchWork.

## 7. Check it worked

```powershell
& $pw call patchwork:context
```

Read `health`: `degraded` should be `false` and `limits` empty. `roots` should show your project.

Then start a new agent session and ask it to call `patchwork__context`. If it can, the MCP server is connected, and its first
answer names any limits.

To check the hook, run this. It should print `0`, since a new project has no proposals:

```powershell
'{"tool_input":{"file_path":"README.md"},"cwd":"."}' | & $pw influence-hook; $LASTEXITCODE
```

## 8. Build the first ACF

The ACF starts empty, so PatchWork can't yet tell you anything about your project. The `acf-authoring` skill builds it. Ask
your agent:

> Use the acf-authoring skill to create this project's ACF.

## When something's wrong

| You see | Do this |
|---|---|
| `plugins` lists nothing | Step 1 |
| `no language pack is available` | Step 2 for your language |
| `renderer.plugin-known`, or an ACF opens as plain text | `plugins allow acf-graph` |
| `this Work Space's language pack is another plugin's` | Harmless: this Work Space uses a different pack |
| A tool you expected isn't listed | Add its capability to `--capabilities`, then restart the session |
| `patchwork:entities` finds nothing in Python, Go or similar | Expected: no pack covers them yet. See *What a language gets* in `acf-authoring` |
| An agent reports `influence.unavailable` | The edits ACF is missing. A person decides whether to run `influence:init` |
| `patchwork.exe` vanished, or a run dies with no error | Antivirus may have quarantined it. On Windows, check `Get-MpThreatDetection`. Restoring it or adding an exclusion is your decision |
