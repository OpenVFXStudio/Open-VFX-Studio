# Contributing

Thank you for wanting to help with Open VFX Studio.

## Code contributions are not accepted

OVS is licensed under **AGPL-3.0-only** (see the README). The code is written by the maintainer alone, so OVS does
not take code from outside: pull requests from outside contributors are closed without being merged.

Issues, ideas and bug reports are welcome at any time. They are read, and the fix or feature is written by the
maintainer. Questions go to [Discussions](https://github.com/OpenVFXStudio/Open-VFX-Studio/discussions).

## Working on OVS

How the maintainer works on the code (and what developer mode points to).

- **Tests first.** Write the failing test, watch it fail, then make it pass. Rust: `cargo test --workspace`;
  TypeScript: `pnpm test` (Vitest projects), `pnpm typecheck`; lint: `pnpm lint:rust` (fmt + clippy `-D warnings`).
  Contract tests (`--project contract`) run against the built `ovs`; keep `tests/contract/mcp.test.ts`'s tool list
  and `crates/ovs-mcp/tests/ts-tools-list.json` in step with `crates/ovs-tools/src/tools.json`. Each crate's
  integration tests build as one binary: a new `tests/<name>.rs` goes into that crate's `tests/all.rs` as
  `mod <name>;` (shared helpers are `use crate::common;`), or Cargo never builds it (`scripts/rust-tests.test.ts`
  checks).
- **Check it in the running app** before calling a UI or end-to-end change done: `cargo build --release -p ovs`,
  `pnpm --filter studio build`, `node apps/desktop/build.mjs`, then start Electron from `apps/desktop` with
  `--remote-debugging-port` and drive it over CDP (the API token is `sessionStorage['ovs.token']` in the page). Use a
  separate `OVS_HOME` and `--user-data-dir` so it never touches an OVS you are using.
- **A locked `target/release/ovs.exe`** (a running `ovs mcp` holds it): rename it aside, then build.
- **Isolate tests from the real home.** Anything that installs, uninstalls or deletes uses a temporary `OVS_HOME`;
  never wipe `~/.ovs` (it holds downloaded Python environments and models).
- **Windows first.** Paths may contain spaces and Korean; pass process arguments as arrays, never a shell string.
  Files are committed with CRLF normalisation.
- **Licences.** Our code is AGPL-3.0-only. Dependencies must pass `pnpm lint:licenses` (npm production dependencies
  and `cargo deny`); the policy is not widened. No GPL code. ffmpeg is OVS's own LGPL build, used through
  `OVS_FFMPEG`. Model recipes state their licence and whether the download is gated, honestly.
- **Words.** Code, docs and commit messages in English. The app ships nine languages: every UI string goes through
  `apps/studio/src/i18n/` (the desktop shell's through `apps/desktop/src/words/`). A new text is written in English and
  Korean first (a test fails when Korean misses one); the other languages show it in English until it is translated, and
  `made-from/waiting.json` lists what waits. After changing an English text, change the other languages with it and mark
  them with `node scripts/words.mjs` (its top says how). Korean: 해요체 for messages, short nouns for buttons and menus.
- **Versions.** `0.x` is the public beta: a new feature raises the middle number (0.2.0), a fix the last (0.2.1); a
  `-beta.N` version (tag `v0.2.0-beta.1`) goes only to users who turned betas on. Set the same version in
  `Cargo.toml` (`[workspace.package]`) and `apps/desktop/package.json`, commit, and push the tag `v<version>`: the
  release workflow builds the installer and publishes it to GitHub Releases, where the installed app finds it.
- **Branches.** `main` can always be released. Work happens on a branch and is merged into `main` when its tests pass.

## Building from source

### Layout

- `crates/` — the core, in Rust. One binary, `ovs`, is the core server (HTTP + WebSocket on 127.0.0.1), the MCP server
  (`ovs mcp`, stdio) and the command line. Crates: `ovs-project` (project model, ops, history, OTIO), `ovs-media`
  (ffprobe/ffmpeg, proxies, waveforms), `ovs-render` (timeline resolve, filter graphs, scene rendering in headless
  Chrome), `ovs-core` (server, jobs, agents), `ovs-tools` (the agent tools, for MCP and for chains), `ovs-mcp`,
  `ovs-disk` (writes files so that a power cut does not lose them), `ovs-signature` (who signed a program), `ovs` (the
  binary).
- `apps/studio` — the editor UI (React, Vite). The core serves its build.
- `apps/desktop` — the desktop window: a thin Electron shell that runs `ovs` as a child process (or reuses a running
  core). No business logic.
- `packages/project` — the project model in TypeScript, used by the studio in the browser.
- `packages/scene` — the scene runtime (`@ovs/scene`) that motion-graphics scenes are written against, and the runtimes
  for HTML scenes, effects and captions with a look; built into `packages/scene/dist/`.
- `playbooks/` — what `ovs connect` installs for an agent (Claude Code skills, Codex `AGENTS.md`), the topic guides
  (`guide/`), and the scenes, title templates and effects OVS ships.
- `recipes/` — the models OVS ships, one folder each (`recipe.json`, and `adapter.py` or a family): one generator
  (Z-Image Turbo) and the tool models OVS features call (Whisper, SAM 2.1, BiRefNet, LaMa, Grounding DINO, Depth
  Anything, DWPose, ViTPose). Other models come from Hugging Face through the agent.
- `families/` — code shared by the models of one family (Z-Image Turbo). `addons/` — the checked add-ons (LoRAs,
  ControlNets). `registry/` — how a signed list of models is published.
- `scripts/ffmpeg` — builds OVS's own ffmpeg from the makers' sources.
- `engine/` — the generator engine (`ovs_engine`, Python), run by the core in its own environment under `~/.ovs`.
- `conformance/` — language-neutral JSON cases the TypeScript project model and the Rust core both pass.
- `tests/contract`, `tests/e2e` — black-box suites that drive the `ovs` binary over HTTP, WebSocket, MCP and the CLI.

### Build

Needs Node 22+, pnpm, and the Rust toolchain in `rust-toolchain.toml`.

```sh
pnpm install
pnpm --filter @ovs/scene build      # packages/scene/dist/scene-runtime.js
pnpm --filter studio build          # apps/studio/dist
pnpm fetch:chrome                   # chrome-headless-shell into .cache/ (scene rendering)
cargo build --release -p ovs        # target/release/ovs[.exe]
```

The installer ships OVS's own LGPL build of FFmpeg: `pnpm --filter desktop run dist` takes it from
`.cache/ffmpeg/<platform>-<arch>/` and stops unless it is the whole build pinned in `apps/desktop/ffmpeg.json`. A core
you run from the workspace uses `OVS_FFMPEG` / `OVS_FFPROBE`, or an ffmpeg on PATH. The generator downloads `uv`,
Python, PyTorch and each model on first use, into `~/.ovs`.

The Windows installer (`apps/desktop/release/Open-VFX-Studio-Setup-<version>.exe`, NSIS, per user, no admin):

```sh
pnpm --filter desktop run dist             # builds everything it packs, then the installer
pnpm --filter desktop run dist -- --dir    # an unpacked folder only (release/win-unpacked), quicker to check
```

### Command line

```sh
ovs connect claude --yes    # register the MCP server with Claude Code and install the OVS skills
ovs connect codex --yes     # the same for Codex (writes ovs-AGENTS.md)
ovs studio [dir]            # start the core if needed and open the studio
ovs new <dir> --name "My video"
ovs core --headless         # run the core in the foreground
ovs mcp                     # the MCP server on stdio (what `connect` registers)
```

`ovs --help` lists the rest (`import`, `timeline`, `ops`, `render`, ...). The desktop app in dev:
`pnpm --filter desktop start` (uses `target/release/ovs`, and does not start with one older than the Rust source).

#### Use OVS from the Claude Code desktop app

OVS gives Claude Code its tools through the `ovs` MCP server, and its know-how through the **ovs-editor skill**:
[`playbooks/claude/ovs-editor/SKILL.md`](playbooks/claude/ovs-editor/SKILL.md) (how to edit, write motion-graphics
scenes, run chains, do VFX, and stop when the user presses Stop), the **ovs-models skill**
([`playbooks/claude/ovs-models/SKILL.md`](playbooks/claude/ovs-models/SKILL.md): bringing a Hugging Face model in on this
PC) and the **ovs-styles skill** ([`playbooks/claude/ovs-styles/SKILL.md`](playbooks/claude/ovs-styles/SKILL.md): making
and using styles).

1. Register them once: `ovs connect claude --yes` registers the MCP server and installs the three skills. Run it again
   after an OVS update: it skips what is set up already and brings each skill up to date (an edited one is kept as
   its `SKILL.md.bak`). Without the `ovs` command, copy the skills by hand, from this folder in PowerShell:

   ```powershell
   foreach ($s in "ovs-editor", "ovs-models", "ovs-styles") { New-Item -ItemType Directory -Force "$HOME\.claude\skills\$s" | Out-Null; Copy-Item "playbooks\claude\$s\SKILL.md" "$HOME\.claude\skills\$s\SKILL.md" }
   ```

   Or on GitHub: open each file above, choose **Raw**, and save it as `~/.claude/skills/<name>/SKILL.md`. Copy them
   again when they change (they are updated with OVS).
2. Start OVS and open the project (File → New project / Open project): the agent edits the project open in OVS.
3. Nothing has to be chosen in OVS: the desktop app edits without a question, unless the agent in OVS is working at that
   moment. The agent window (the round button, or Ctrl+J) shows the connection under **In your own app**, and its
   **Connect** button does step 1 too.
4. Start a **new** session in the Claude Code desktop app (skills and MCP servers load when a session starts) and ask,
   for example: "In OVS, add a 3-second title 'Launch day' at the start." Its edits appear live in OVS and undo from
   History in one step.

### Release

OVS updates itself from this repository's GitHub Releases (in-app updates). To release:

1. Set the same version in `apps/desktop/package.json` and in `Cargo.toml` (`[workspace.package]`), e.g. `0.2.0`
   (a beta: `0.2.0-beta.1`). Write `release-notes/<version>.md`: what changed, in a few lines, in English (one line
   per point), the release's description in the feed and in the app's What's new; the release stops without it. Commit.
2. Push the tag: `git tag v0.2.0` then `git push origin v0.2.0`.
3. The Release workflow (`.github/workflows/release.yml`) builds OVS's own ffmpeg from source, then the installer on
   Windows (jobs that may only read), and a last job checks the files and publishes them with ffmpeg's sources. What it
   uses is fixed to commits and versions; how to move one is said at its top. Installed
   copies of OVS find it within 6 hours (or at once with Help › Check for updates). A beta is a pre-release, seen only
   by users who turned on beta versions.

### Environment variables

The core reads:

| Variable | Meaning |
| --- | --- |
| `OVS_HOME` | OVS's own folder: `session.json` (port, token, pid), `settings.json`, the Python environments, and the models unless they were moved in Settings. Default `~/.ovs`. |
| `OVS_PORT` | Port for `ovs core` when `--port` is not given. Default `47811`; `0` picks a free port. |
| `OVS_FFMPEG`, `OVS_FFPROBE` | The ffmpeg / ffprobe executables. Default: the one shipped beside `ovs`, then one an earlier version downloaded, then PATH. A set but missing path is a `MissingTool` error. |
| `OVS_ENCODERS` | `software` makes video without the graphics card (Windows' own H.264 encoder), for a driver that fails. Default: the card's encoder when a short trial with it works. |
| `OVS_CHROME` | Chrome for scene rendering. Default: the bundled chrome-headless-shell next to `ovs`, else the dev cache `.cache/chrome-headless-shell/`, else the system Chrome. |
| `OVS_SCENE_GPU` | `0` renders scenes with Chrome's software WebGL (SwiftShader) instead of the GPU. Default: WebGL on the GPU (Direct3D 11 on Windows), with Chrome falling back to SwiftShader by itself when there is none; the rest of the page is always drawn on the CPU. |
| `OVS_UPDATE_FEED` | A URL of a generic update feed (a folder with `latest.yml` and the installer) used instead of GitHub Releases, to check the update flow locally. |
| `OVS_SCENE_PAGES` | How many Chrome pages render a scene's frames in turns (1–16). Default: worked out per PC and render — half the logical cores, what half the free memory holds (~180 MB a 1080p page, ~360 MB a 4K one), 6 up to 1080p and 3 at 4K, whichever is fewest. The output is the same for any number. |
| `OVS_ESBUILD` | The esbuild executable used to bundle scenes. Default: `esbuild` next to `ovs`, else the workspace's copy. |
| `OVS_SCENE_RUNTIME` | The scene runtime bundle. Default: `scene-runtime.js` next to `ovs`, else `packages/scene/dist/scene-runtime.js` in the workspace. |
| `OVS_STUDIO_DIST` | The studio build the core serves. Default: `studio/` next to `ovs`, else `apps/studio/dist` in the workspace. |
| `OVS_RECIPES` | The generator's recipes. Default: `recipes/` next to `ovs`, else the workspace's. |
| `OVS_FAMILIES` | The model families. Default: `families/` next to `ovs`, else the workspace's. |
| `OVS_REGISTRY_URL` | Where the signed list of model connections is fetched from; empty: nowhere. Default: the collection's address in `registry.rs`, empty until the collection is online. |
| `OVS_GPU` | `none` hides the graphics card, to check OVS as on a PC without one. |
| `OVS_SECRETS` | `memory` keeps keys and sign-ins in memory instead of the keychain, which is one for the whole computer. `cargo test` and `cargo run` set it. |
| `OVS_ENGINE` | The generator engine's Python package folder. Default: `engine/` next to `ovs`, else the workspace's. |
| `OVS_FONT` | Font file for captions without a look in renders. Default `C:/Windows/Fonts/malgun.ttf`. |

### Tests

```sh
pnpm test            # vitest: project, scene, studio, desktop, conformance, scripts, and contract + e2e against
                     # target/release/ovs (build it first: cargo build --release -p ovs; OVS_BIN overrides it)
pnpm test:rust       # cargo test --workspace (needs Node on the PATH: each test program gets its own temporary folder)
pnpm test:parity     # contract + e2e in strict media mode, also under a `내 영상 프로젝트` temp dir
pnpm test:engine     # the Python engine's tests, with the engine's own Python (installed by OVS on first use)
pnpm lint:rust       # cargo fmt --check + clippy -D warnings
pnpm lint:licenses   # npm + cargo deny license checks
pnpm typecheck
```
