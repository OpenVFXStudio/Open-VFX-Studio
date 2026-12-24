# Use your agent

Open the agent window with the round button at the bottom right, or Ctrl+J (⌘J on a Mac), and choose where you talk.

## Chat here

You talk inside OVS, and OVS runs the agent you have:

- **Claude Code** and **Codex**: the program you installed, or the one inside its desktop app. Sign in once with your Claude or ChatGPT account, or pay by API key.
- **Antigravity**: Google's [Antigravity CLI](https://antigravity.google/docs/getting-started/?tab=cli). The Antigravity app alone is not enough. Sign in with your Google account.
- **Other**: the start command of any agent that speaks the Agent Client Protocol (ACP).

You can pick the model and how much it thinks. **Auto** takes the best model your account has and shows its name.

## In your own app

Keep talking to Claude Code (its desktop app or the terminal), Codex, Antigravity or another agent where you always do. Press **Connect** beside it and start a new session there. What it changes shows in OVS at once.

Your agent gets two things: the `ovs` MCP server, which gives it the tools, and OVS's skills, which tell it how to use them.

### Connect with a command

One command does the same as the button.

**Claude Code**, on Windows in PowerShell:

```powershell
& "$env:LOCALAPPDATA\Programs\Open VFX Studio\resources\ovs.exe" connect claude --yes
```

On a Mac:

```sh
"/Applications/Open VFX Studio.app/Contents/Resources/ovs" connect claude --yes
```

It registers the `ovs` server for every project and puts the skills `ovs-editor`, `ovs-models` and `ovs-styles` into `~/.claude/skills/`. Run it again after an update of OVS.

**Codex**: the same command with `codex` in place of `claude`. It adds an `[mcp_servers.ovs]` block to `~/.codex/config.toml` and writes the guide to `~/.codex/ovs-AGENTS.md`. Name that file in your `AGENTS.md`. OVS keeps the guide up to date; a copy you edited is kept as `ovs-AGENTS.md.bak`.

**Any other MCP client**: add a stdio server named `ovs` that runs the same `ovs` program with the argument `mcp`, and give the agent [playbooks/AGENTS.md](../playbooks/AGENTS.md) to read.

### Then

Open your project in OVS, start a **new** session in your agent (tools and skills load when a session starts), and ask. If the agent in OVS is working at that moment, OVS asks you who goes on.
