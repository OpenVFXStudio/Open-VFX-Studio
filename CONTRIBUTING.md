# Contributing

Thank you for wanting to help with Open VFX Studio.

OVS does not take code from outside: the maintainer writes it alone, and pull requests are closed without being merged.
Bug reports and ideas are welcome in [Issues](https://github.com/OpenVFXStudio/Open-VFX-Studio/issues/new/choose),
questions in [Discussions](https://github.com/OpenVFXStudio/Open-VFX-Studio/discussions).

## Build it yourself

You need Node 22 or newer, pnpm, the Rust toolchain in `rust-toolchain.toml`, and ffmpeg on the PATH.

```sh
pnpm install
pnpm --filter @ovs/scene build
pnpm --filter studio build
pnpm fetch:chrome                 # draws the scenes
cargo build --release -p ovs
pnpm --filter desktop start       # opens OVS
```

`pnpm --filter desktop run dist` makes the installer, or the disk image on a Mac. It packs OVS's own ffmpeg, which has to
be built before from its makers' sources, with what is in `scripts/ffmpeg`.

## Changing your copy

Developer mode sends your agent here. The code is under AGPL-3.0-only; the name and logo are not ([TRADEMARKS.md](TRADEMARKS.md)).

- Tests first: write the failing test, then make it pass. `pnpm test`, `pnpm test:rust`, `pnpm typecheck`, `pnpm lint:rust`.
- Look at the change in the running app, with an `OVS_HOME` of its own, so that it never touches the OVS you use.
- Never delete `~/.ovs`: it holds your models and settings.
- Paths may hold spaces and any language. Pass a program its arguments as a list, never as one shell line.
- Every text people see goes through `apps/studio/src/i18n/`, or `apps/desktop/src/words/` for the desktop window.
