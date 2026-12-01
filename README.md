# gentle-view

Review the visual changes of a pull request without clicking through the app
yourself: `gentle-view` launches any unmodified GPUI desktop app, drives it from
the outside (keyboard, mouse, accessibility tree) and captures screenshots, so an
agent can compare what the UI looks like before and after a change. The target
app needs no crate, feature flag or code change — the tool sits outside it, like
Playwright does for the web.

## Status

Early. Windows only. The commands documented below are the ones that exist
today; everything else is on the [roadmap](#roadmap).

| What exists today | What it does |
|---|---|
| `gentle-view --version` | Print the version |
| `gentle-view --help` | Print the available commands |
| `gentle-view doctor` / `doctor --json` | Report the OS, the CPU architecture, the active OS backend and the status of each capability |

Window listing, launching, screenshots, typing, clicks and the accessibility tree
are defined in the code but not implemented yet: `doctor` reports them as
`not implemented yet` and every backend call returns an error instead of
pretending to work.

## Requirements

- Windows 10 (1903 or newer) or Windows 11.
- Rust installed with [rustup](https://rustup.rs), using the **MSVC** toolchain:
  `x86_64-pc-windows-msvc`, the rustup default host on Windows. The
  `windows-gnu` toolchain is **not supported**: linking fails with
  `error calling dlltool 'dlltool.exe': program not found` unless MinGW binutils
  are installed on `PATH`.
- Visual Studio Build Tools with the "Desktop development with C++" workload,
  which provides `link.exe`. A Visual Studio installation that includes that
  workload works too.
- `cargo` on `PATH`.
- A target app: any GPUI desktop application, built as a normal binary.

Linux (X11) and macOS are not supported yet.

## Install (humans)

First check which toolchain you are on:

```bash
rustup show
```

Look at the `Default host` line and at the active toolchain line: both should
mention `msvc`.

If it ends in `-msvc`, install directly:

```bash
cargo install --git https://github.com/Mayloparra24/gentle-view --locked
```

If it ends in `-gnu`, install the MSVC toolchain once and install with it. Visual
Studio Build Tools with the "Desktop development with C++" workload are still
required, because `-msvc` links with `link.exe`:

```bash
rustup toolchain install stable-msvc
cargo +stable-msvc install --git https://github.com/Mayloparra24/gentle-view --locked
```

If the linker is missing, the install stops with `link.exe not found`. Install
the build tools, open a new terminal and repeat the install:

```powershell
winget install --id Microsoft.VisualStudio.2022.BuildTools --override "--quiet --wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```

Verify the install:

```bash
gentle-view --version
gentle-view doctor
```

If `gentle-view` is not found afterwards, `cargo` installed it in `~/.cargo/bin`;
add that directory to `PATH` and open a new terminal.

## Install with an AI agent

Copy the whole block below into your agent (Claude Code, Codex, Cursor, anything
that can run shell commands) together with the repository URL
`https://github.com/Mayloparra24/gentle-view`. It is self-contained: the agent
needs no other context.

```text
Install the CLI `gentle-view` from https://github.com/Mayloparra24/gentle-view
on this machine. Follow these steps in order and do not skip any.

1. Check the platform.
   - This tool supports Windows 10 (1903+) and Windows 11 only.
   - On Linux or macOS, stop here and report that the platform is unsupported.

2. Check the Rust toolchain.
   - Run `rustc --version` and `cargo --version`.
   - If both print a version, go to step 3.
   - If either is missing, install Rust with rustup:
     - Windows (PowerShell): `winget install --id Rustlang.Rustup`
     - After installing, open a new shell and re-run `cargo --version`.

3. Check that the active toolchain is the MSVC one.
   - Run: `rustup show`
   - Look at the active toolchain and at `Default host`. It must be
     `x86_64-pc-windows-msvc`, the rustup default on Windows.
   - If the active toolchain ends in `-gnu`, run:
     `rustup toolchain install stable-msvc`
     and add `+stable-msvc` to every cargo command below, for example
     `cargo +stable-msvc install ...`. The `windows-gnu` toolchain is not
     supported: it fails with `dlltool.exe: program not found`.

4. Install the CLI.
   - Run: `cargo install --git https://github.com/Mayloparra24/gentle-view --locked`
   - If step 3 switched toolchains, run instead:
     `cargo +stable-msvc install --git https://github.com/Mayloparra24/gentle-view --locked`
   - The install takes a few minutes; a nonzero exit code is a failure.

5. Verify the install.
   - Run: `gentle-view --version`
     Expected output: `gentle-view <version>`, for example `gentle-view 0.1.0`.
   - Run: `gentle-view doctor --json`
     Expected: one JSON object with the keys `os`, `arch`, `backend` and
     `capabilities`. On Windows, `os` is "windows" and `backend` is "windows".
     Every capability currently reports "not_implemented_yet"; that is expected
     for this early version and is not an install failure.

6. If step 4 failed because the linker is missing (`link.exe not found` or any
   other linker error), install the Visual Studio C++ build tools, open a NEW
   shell, and repeat step 4:
   `winget install --id Microsoft.VisualStudio.2022.BuildTools --override "--quiet --wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"`
   A new shell may be needed before `link.exe` is on `PATH`.

7. If any other step failed, report back with:
   - the exact command you ran,
   - its exit code,
   - the full error output,
   - the output of `rustc --version`, `cargo --version` and `rustup show`.
   Do not retry with a different tool, a fork or a manual `git clone`; report
   the failure instead.
```

## Usage

Every command accepts the global `--json` flag, which prints one JSON object per
invocation so an agent can parse the result.

```bash
# What platform is this, and what does the backend support?
gentle-view doctor
gentle-view doctor --json

# Same thing, machine-readable
gentle-view --json doctor
```

Plain-text `doctor` output looks like this:

```text
os: windows
arch: x86_64
backend: windows
capabilities:
  window listing: not implemented yet
  launch: not implemented yet
  capture: not implemented yet
  input: not implemented yet
  accessibility: not implemented yet
```

Exit codes: `0` on success, non-zero with a message on stderr on error.

## Roadmap

Windows, in order:

1. `windows` (list windows), `launch` (start a binary with an isolated config
   directory and print its window), `focus`, `resize`.
2. `screenshot`: capture a window to a PNG file with Windows Graphics Capture.
3. Input: `type` (Unicode text), `key` (shortcuts and chords by virtual key, so
   a Spanish keyboard layout does not get in the way), `click`, `scroll`, and an
   experimental focus-free mode that posts messages to the window.
4. `tree`: read the UI Automation accessibility tree, and click elements by
   selector instead of by pixel.

After that:

5. MCP server on top of the same core, so an agent gets the commands as tools.
6. Scenarios and a base-vs-head visual diff for PR review.
7. Linux (X11) and then macOS, behind the same `Backend` trait.

## License

MIT. See [LICENSE](LICENSE).

<a href="https://github.com/Gentleman-Programming/gentle-ai">
  <img width="220" src="https://raw.githubusercontent.com/Gentleman-Programming/gentle-ai/main/docs/assets/brand/built-with-gentle-ai.png" alt="Built with Gentle-AI" />
</a>
