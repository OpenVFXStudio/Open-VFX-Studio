<p align="center">
  <img src="apps/desktop/assets/icon.png" alt="Open VFX Studio" width="128">
</p>

<h1 align="center">Open VFX Studio (OVS)</h1>

<p align="center">
  <a href="https://openvfxstudio.com">Website</a> ·
  <a href="https://github.com/OpenVFXStudio/Open-VFX-Studio/releases">Download</a> ·
  <a href="https://youtu.be/Vl-5X4CAQ8o">Intro video</a> ·
  <b>Public beta</b> (v0.1.0, Windows + NVIDIA)
</p>

A video editor you and your coding agent (Claude Code, Codex) work in together: the agent edits the project through
MCP tools while you watch and edit the same timeline live in the studio.

**Free and open source, for good.** Every Open VFX Studio product is open source, and none of them is sold. There is
no fee, royalty or revenue share on anything you make with them: what you make is yours. The work is kept going by
supporters.

**Who makes it.** Open VFX Studio is made by **Josh Cho** ([LinkedIn](https://www.linkedin.com/in/josh-cho-731620158),
[GitHub](https://github.com/joshcho96)), in the [OpenVFXStudio](https://github.com/OpenVFXStudio) organization.

## Download

The Windows installer is on the [Releases](https://github.com/OpenVFXStudio/Open-VFX-Studio/releases) page (public beta;
Windows 10/11 and an NVIDIA graphics card for local models). The installed app updates itself from the same page.

### Code signing policy

Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by
[SignPath Foundation](https://signpath.org) (applied for; until it is granted the installer is unsigned).

- Committers and reviewers: [Josh Cho](https://github.com/joshcho96)
- Approvers: [Josh Cho](https://github.com/joshcho96)

Only installers built by this repository's release workflow from a tagged commit are signed.

Privacy: OVS sends no usage data. It connects to the internet only to check this repository for app updates and to
download what it needs: the models and add-ons you pick, and its own FFmpeg and Python runtime. Your agent may connect to its own
service as you set it up.

## Layout

- `crates/` — the core, in Rust. One binary, `ovs`, is the core server (HTTP + WebSocket on 127.0.0.1), the MCP server
  (`ovs mcp`, stdio) and the command line. Crates: `ovs-project` (project model, ops, history, OTIO), `ovs-media`
  (ffprobe/ffmpeg, proxies, waveforms), `ovs-render` (timeline resolve, filter graphs, scene rendering in headless
  Chrome), `ovs-core` (server, jobs, agents), `ovs-mcp`, `ovs` (the binary).
- `apps/studio` — the editor UI (React, Vite). The core serves its build.
- `apps/desktop` — the desktop window: a thin Electron shell that runs `ovs` as a child process (or reuses a running
  core). No business logic.
- `packages/project` — the project model in TypeScript, used by the studio in the browser.
- `packages/scene` — the scene runtime (`@ovs/scene`) that motion-graphics scenes are written against; built into
  `packages/scene/dist/scene-runtime.js`.
- `playbooks/` — what `ovs connect` installs for an agent (Claude Code skill, Codex `AGENTS.md`).
- `recipes/` — the generator's models, one folder each (`recipe.json` + `adapter.py`): Z-Image Turbo, Wan 2.1 1.3B,
  Whisper large-v3 turbo.
- `engine/` — the generator engine (`ovs_engine`, Python), run by the core in its own environment under `~/.ovs`.
- `conformance/` — language-neutral JSON cases the TypeScript project model and the Rust core both pass.
- `tests/contract`, `tests/e2e` — black-box suites that drive the `ovs` binary over HTTP, WebSocket, MCP and the CLI.

## Build

Needs Node 22+, pnpm, and the Rust toolchain in `rust-toolchain.toml`.

```sh
pnpm install
pnpm --filter @ovs/scene build      # packages/scene/dist/scene-runtime.js
pnpm --filter studio build          # apps/studio/dist
pnpm fetch:chrome                   # chrome-headless-shell into .cache/ (scene rendering)
cargo build --release -p ovs        # target/release/ovs[.exe]
```

FFmpeg is not bundled: the app downloads its own LGPL build on first start (or set `OVS_FFMPEG` / `OVS_FFPROBE`). The
generator downloads `uv`, Python, PyTorch and each model on first use, into `~/.ovs`.

The Windows installer (`apps/desktop/release/Open-VFX-Studio-Setup-<version>.exe`, NSIS, per user, no admin):

```sh
pnpm --filter desktop run dist             # builds everything it packs, then the installer
pnpm --filter desktop run dist -- --dir    # an unpacked folder only (release/win-unpacked), quicker to check
```

## Use

```sh
ovs connect claude --yes    # register the MCP server with Claude Code and install the ovs-editor and ovs-models skills
ovs connect codex --yes     # the same for Codex (writes ovs-AGENTS.md)
ovs studio [dir]            # start the core if needed and open the studio
ovs new <dir> --name "My video"
ovs core --headless         # run the core in the foreground
ovs mcp                     # the MCP server on stdio (what `connect` registers)
```

`ovs --help` lists the rest (`import`, `timeline`, `ops`, `render`, ...). The desktop app in dev:
`pnpm --filter desktop start` (uses `target/release/ovs`).

### Use OVS from the Claude Code desktop app

OVS gives Claude Code its tools through the `ovs` MCP server, and its know-how through the **ovs-editor skill**:
[`playbooks/claude/ovs-editor/SKILL.md`](playbooks/claude/ovs-editor/SKILL.md) (how to edit, write motion-graphics
scenes, run chains, do VFX, and stop when the user presses Stop), and the **ovs-models skill**
([`playbooks/claude/ovs-models/SKILL.md`](playbooks/claude/ovs-models/SKILL.md): bringing a Hugging Face image or
video model in on this PC).

1. Register them once: `ovs connect claude --yes` registers the MCP server and installs both skills. Run it again
   after an OVS update: it skips what is set up already and brings each skill up to date (an edited one is kept as
   its `SKILL.md.bak`). Without the `ovs` command, copy the skills by hand, from this folder in PowerShell:

   ```powershell
   foreach ($s in "ovs-editor", "ovs-models") { New-Item -ItemType Directory -Force "$HOME\.claude\skills\$s" | Out-Null; Copy-Item "playbooks\claude\$s\SKILL.md" "$HOME\.claude\skills\$s\SKILL.md" }
   ```

   Or on GitHub: open each file above, choose **Raw**, and save it as `~/.claude/skills/ovs-editor/SKILL.md` and
   `~/.claude/skills/ovs-models/SKILL.md`. Copy them again when they change (they are updated with OVS).
2. Start OVS and open the project (File → New project / Open project): the agent edits the project open in OVS.
3. In OVS's **Agent** tab pick **Claude Code desktop app**, so editing control goes to it (one editor at a time).
4. Start a **new** session in the Claude Code desktop app (skills and MCP servers load when a session starts) and ask,
   for example: "In OVS, add a 3-second title 'Launch day' at the start." Its edits appear live in OVS and undo from
   History in one step.

## Release

OVS updates itself from this repository's GitHub Releases (in-app updates). To release:

1. Set the same version in `apps/desktop/package.json` and in `Cargo.toml` (`[workspace.package]`), e.g. `0.2.0`
   (a beta: `0.2.0-beta.1`), and commit.
2. Push the tag: `git tag v0.2.0` then `git push origin v0.2.0`.
3. The Release workflow (`.github/workflows/release.yml`) builds the installer on Windows and publishes it; installed
   copies of OVS find it within 6 hours (or at once with Help › Check for updates). A beta is a pre-release, seen only
   by users who turned on beta versions.

## Environment variables

The core reads:

| Variable | Meaning |
| --- | --- |
| `OVS_HOME` | Folder for `session.json` (port, token, pid) and `settings.json`. Default `~/.ovs`. |
| `OVS_PORT` | Port for `ovs core` when `--port` is not given. Default `47811`; `0` picks a free port. |
| `OVS_FFMPEG`, `OVS_FFPROBE` | The ffmpeg / ffprobe executables. Default: found on PATH. A set but missing path is a `MissingTool` error. |
| `OVS_CHROME` | Chrome for scene rendering. Default: the bundled chrome-headless-shell next to `ovs`, else the dev cache `.cache/chrome-headless-shell/`, else the system Chrome. |
| `OVS_SCENE_GPU` | `0` renders scenes with Chrome's software WebGL (SwiftShader) instead of the GPU. Default: WebGL on the GPU (Direct3D 11 on Windows), with Chrome falling back to SwiftShader by itself when there is none; the rest of the page is always drawn on the CPU. |
| `OVS_UPDATE_FEED` | A URL of a generic update feed (a folder with `latest.yml` and the installer) used instead of GitHub Releases, to check the update flow locally. |
| `OVS_SCENE_PAGES` | How many Chrome pages render a scene's frames in turns (1–16). Default: worked out per PC and render — half the logical cores, what half the free memory holds (~180 MB a 1080p page, ~360 MB a 4K one), 6 up to 1080p and 3 at 4K, whichever is fewest. The output is the same for any number. |
| `OVS_ESBUILD` | The esbuild executable used to bundle scenes. Default: `esbuild` next to `ovs`, else the workspace's copy. |
| `OVS_SCENE_RUNTIME` | The scene runtime bundle. Default: `scene-runtime.js` next to `ovs`, else `packages/scene/dist/scene-runtime.js` in the workspace. |
| `OVS_STUDIO_DIST` | The studio build the core serves. Default: `studio/` next to `ovs`, else `apps/studio/dist` in the workspace. |
| `OVS_RECIPES` | The generator's recipes. Default: `recipes/` next to `ovs`, else the workspace's. |
| `OVS_ENGINE` | The generator engine's Python package folder. Default: `engine/` next to `ovs`, else the workspace's. |
| `OVS_FONT` | Font file for captions in renders. Default `C:/Windows/Fonts/malgun.ttf`. |

## Tests

```sh
pnpm test            # vitest: project, scene, studio, desktop, conformance, scripts, and contract + e2e against
                     # target/release/ovs (built first by tests/contract/global-setup.ts; OVS_BIN overrides it)
pnpm test:rust       # cargo test --workspace
pnpm test:parity     # contract + e2e in strict media mode, also under a `내 영상 프로젝트` temp dir
pnpm lint:rust       # cargo fmt --check + clippy -D warnings
pnpm lint:licenses   # npm + cargo deny license checks
pnpm typecheck
```

## License

Open VFX Studio is licensed under the **GNU Affero General Public License v3.0 only** (AGPL-3.0-only); see
`LICENSE`. You may use, study, change and share it. If you distribute OVS, or a changed version of it, or let people
use a changed version over a network, you must make its complete source available to them under the same licence.

There is no separate commercial licence: AGPL-3.0-only is the only licence, for everyone.

Contributions: OVS does not accept code from outside; issues, ideas and bug reports are welcome (see
[CONTRIBUTING.md](CONTRIBUTING.md)).

## How it is run

Open VFX Studio is run as an agent-driven company: AI agents do the company's work, and the aim is for every role,
chief executive, technology, marketing and finance, to be done by agents. Today Josh does the technology role with
them, and hands more over as the agents get better.
