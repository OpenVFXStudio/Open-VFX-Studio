# Contributing

Thank you for wanting to help with Open VFX Studio.

## Code contributions are not accepted

OVS is licensed under **AGPL-3.0-only** (see the README). The code is written by the maintainer alone, so OVS does
not take code from outside: pull requests from outside contributors are closed without being merged.

Issues, ideas and bug reports are welcome at any time. They are read, and the fix or feature is written by the
maintainer.

## Working on OVS

How the maintainer works on the code (and what developer mode points to).

- **Tests first.** Write the failing test, watch it fail, then make it pass. Rust: `cargo test --workspace`;
  TypeScript: `pnpm test` (Vitest projects), `pnpm typecheck`; lint: `pnpm lint:rust` (fmt + clippy `-D warnings`).
  Contract tests (`--project contract`) run against the built `ovs`; keep `tests/contract/mcp.test.ts`'s tool list
  and `crates/ovs-mcp/tests/ts-tools-list.json` in step with `crates/ovs-tools/src/tools.json`.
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
- **Words.** Code, docs and commit messages in English. The app ships English and Korean: every UI string goes
  through `apps/studio/src/i18n/` (a test fails when Korean misses one). Korean: 해요체 for messages, short nouns for buttons and menus.
- **Versions.** `0.x` is the public beta: a new feature raises the middle number (0.2.0), a fix the last (0.2.1); a
  `-beta.N` version (tag `v0.2.0-beta.1`) goes only to users who turned betas on. Set the same version in
  `Cargo.toml` (`[workspace.package]`) and `apps/desktop/package.json`, commit, and push the tag `v<version>`: the
  release workflow builds the installer and publishes it to GitHub Releases, where the installed app finds it.
- **Branches.** `main` can always be released. Work happens on a branch and is merged into `main` when its tests pass.
