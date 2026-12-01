# GPUI fixture

A tiny standalone GPUI app that `gentle-view` drives from the outside during the
Windows spike recorded in [`docs/spikes/windows.md`](../../docs/spikes/windows.md).
It is not part of the `gentle-view` crate and it never builds with it: it has its
own Cargo workspace, so `cargo build` in the repository root ignores it.

What it shows, so that a screenshot or an accessibility tree can prove that
input arrived:

- A window titled `gentle-view gpui fixture`, with a heading and a text input
  (`Role::TextInput`, accessible name `Message`).
- A `Save` button (`Role::Button`) that copies the text input into a visible
  `saved: ...` label.
- The `ctrl+shift+p` shortcut, which toggles a small palette overlay
  (`Role::Dialog`, accessible name `Command palette`).
- A `last action: ...` line, which every accepted action updates: `typing`,
  `Save clicked`, `ctrl+shift+p`.

Every widget carries an accessibility role and name, because the spike measures
how much of that an external UI Automation client can see.

## Build and run

It needs Rust with the MSVC toolchain and Visual Studio Build Tools, the same
requirements as `gentle-view` itself (see the [main README](../../README.md)).
The first build downloads zed's GPUI at the revision pinned in `Cargo.toml` and
compiles it, so it takes several minutes.

```bash
cargo +stable-x86_64-pc-windows-msvc run
```

`target/` here is its own build directory and is ignored by the repository's
`.gitignore`.
