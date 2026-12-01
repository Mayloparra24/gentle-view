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
| `gentle-view windows` | List the visible top-level windows with their id, pid, process name, title and bounds |
| `gentle-view launch` | Start a program and print the first window it opens |
| `gentle-view focus` | Bring a window to the foreground |
| `gentle-view resize` | Set the client area of a window to an exact size |
| `gentle-view screenshot` | Capture a window as a PNG file with Windows Graphics Capture |
| `gentle-view type` | Type Unicode text into a window, independent of the keyboard layout |
| `gentle-view key` | Press a key, a shortcut (`ctrl+shift+p`) or a sequence of shortcuts |
| `gentle-view click` / `hover` / `drag` | Click, move and drag at a client-area pixel, with any mouse button |
| `gentle-view scroll` | Scroll with the mouse wheel, at the middle of the window or at a pixel |
| `gentle-view mcp` | Serve the same capabilities as tools over the Model Context Protocol, so an agent drives a window and gets screenshots as images |

The accessibility tree is defined in the code but not implemented yet: `doctor`
reports it as `not implemented yet` and the backend call returns an error
instead of pretending to work.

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
     `window_listing`, `launch`, `window_control`, `capture` and `input` report
     "implemented". `accessibility` reports "not_implemented_yet"; that is
     expected for this early version and is not an install failure.

6. If step 4 failed because the linker is missing (`link.exe not found` or any
   other linker error), install the Visual Studio C++ build tools, open a NEW
   shell, and repeat step 4:
   `winget install --id Microsoft.VisualStudio.2022.BuildTools --override "--quiet --wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"`
   A new shell may be needed before `link.exe` is on `PATH`.

7. Optional, and recommended when the agent is going to review a desktop app:
   register the MCP server, so the agent drives the app with tools instead of
   shell commands.
   - Claude Code: `claude mcp add gentle-view -- gentle-view mcp`
   - Any other client that keeps its servers in a JSON `mcpServers` block:
     add `"gentle-view": { "command": "gentle-view", "args": ["mcp"] }`.
   - Do not install a wrapper, a proxy or a different server for this: the CLI
     you installed in step 4 serves it with its own `mcp` subcommand.

8. If any other step failed, report back with:
   - the exact command you ran,
   - its exit code,
   - the full error output,
   - the output of `rustc --version`, `cargo --version` and `rustup show`.
   Do not retry with a different tool, a fork or a manual `git clone`; report
   the failure instead.
```

## Use it from an AI agent (MCP)

`gentle-view mcp` is the same tool as a [Model Context Protocol](https://modelcontextprotocol.io)
server over stdio: an agent gets the commands as tools, and a screenshot comes
back as an image it can look at instead of a path it has to open. Asking an
agent to review the visual changes of a PR means one conversation, not a list of
shell commands to copy.

Register it once. In Claude Code:

```bash
claude mcp add gentle-view -- gentle-view mcp
```

Any other client that keeps its servers in a JSON `mcpServers` block (Cursor and
most others; a client that uses TOML or a settings screen takes the same command
and argument) reads this:

```json
{
  "mcpServers": {
    "gentle-view": {
      "command": "gentle-view",
      "args": ["mcp"]
    }
  }
}
```

The server adds no state of its own: it starts when the client starts it and
drives whatever window you point it at, so there is nothing else to configure.
`gentle-view doctor` reports it as `mcp_server: stdio`.

The tools are the commands, with the same arguments and the same window ids:

| Tool | What it does |
|---|---|
| `list_windows` | List the visible windows, optionally filtered by `pid` and `title` |
| `launch` | Start a program, wait for its first window and report it |
| `focus` | Bring a window to the foreground |
| `resize` | Set the client area to an exact `size`, for example `1280x720` |
| `screenshot` | Return the window as a PNG image, with its width, height and window id |
| `type_text` | Type Unicode text; a newline types Enter |
| `press_keys` | Press a key, a shortcut or a sequence of shortcuts (`"ctrl+k ctrl+s"`) |
| `click` | Click a client point, with any button and any number of clicks |
| `hover` | Move the mouse to a client point |
| `drag` | Press, move and release between two client points |
| `scroll` | Scroll with the wheel, at a point or at the middle of the window |

Every coordinate and size is the same physical pixel of a screenshot of the
window's client area, exactly as in the command line. The input tools also take
`no_focus` for the post-message delivery described below, and `screenshot` takes
`frame` for the whole window and `save_path` to also write the PNG where you can
open it later.

A review of one change, as the agent calls it:

```text
1. list_windows   {"title": "gentle-shell"}          → the window id, or
   launch         {"program": "C:\\path\\to\\app.exe"}
2. resize         {"window_id": 131072, "size": "1280x720"}
3. screenshot     {"window_id": 131072}              → the image, 1280x720
4. click          {"window_id": 131072, "x": 420, "y": 180}
   type_text      {"window_id": 131072, "text": "hola ñandú"}
5. screenshot     {"window_id": 131072, "save_path": "after.png"}
```

A tool that fails — a window id that does not exist, a minimized window, a point
outside the client area, an unknown key — answers with `isError: true` and the
same message the command line prints. The server keeps running, so the agent
reads the message and corrects the call instead of losing the connection. Only
protocol messages travel on stdout; warnings and anything else the server has to
say go to stderr, as an MCP client expects.

## Usage

Every command accepts the global `--json` flag, which prints the answer as JSON
(one object, or one array for `windows`) so an agent can parse the result.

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
mcp_server: stdio
capabilities:
  window listing: implemented
  launch: implemented
  focus/resize: implemented
  capture: implemented
  input: implemented
  accessibility: not implemented yet
```

Exit codes: `0` on success, non-zero with a message on stderr on error.

### Every coordinate and size is a physical pixel

At start `gentle-view` marks itself per-monitor DPI aware (v2), so neither
Windows nor the tool scales the numbers it prints or accepts: a window on a
150%-scaled monitor reports the same coordinates and sizes a screenshot of it
would have. That is what makes `resize` reproducible across machines.

### List the windows

```bash
gentle-view windows                     # every visible top-level window
gentle-view windows --json              # the same as a JSON array
gentle-view windows --pid 8123          # only windows of that process
gentle-view windows --title gentle      # only titles containing "gentle"
```

`--title` is a case-insensitive substring match, and both filters can be
combined. Hidden windows and windows Windows cloaked (another virtual desktop, a
suspended app) are not listed. Text output is one block per window:

```text
id: 131072
pid: 8123
process_name: notepad.exe
title: Untitled - Notepad
bounds: x=120 y=140 width=800 height=600
```

The `id` is the native window handle as a decimal integer; every other command
addresses a window by it.

### Start an app

```bash
gentle-view launch -- notepad.exe
gentle-view launch --timeout 40 -- "C:\path\to\app.exe" --some-flag
gentle-view launch --json -- notepad.exe
```

`launch` starts the program, waits until a visible top-level window belonging to
that process **or to one of the processes it started** appears, and prints it in
the same shape as `windows`, plus the pid of the process it started. The default
wait is 20 seconds; `--timeout` changes it. A program that cannot be started, or
that opens no window in time, exits non-zero with the reason on stderr.

That is why the started pid and the pid inside the window block can differ: an
app that hands its window to another process (Notepad starts, then the real
Notepad opens the window) reports them apart. Address the window by its `id`, or
look it up with `windows --pid <pid of the window>`.

The app keeps running after `gentle-view` exits, so the window it printed stays
available for the next commands. The tool does not change the environment of the
app: it inherits the one of the `gentle-view` process, so an agent that needs a
throwaway config directory sets the variables (`APPDATA`, `HOME`, …) before it
runs `gentle-view`, and the app inherits them.

### Drive a window

```bash
# Find an app that is already running, or start one and use the id it printed
gentle-view windows --title gentle
gentle-view focus 131072
gentle-view resize 131072 1280x720
```

`focus` brings the window to the foreground. Windows only lets the foreground
process raise a window (`ForegroundLockTimeout`), so `focus` uses the standard
input-attachment workaround and then **verifies** `GetForegroundWindow`: when
Windows keeps another window in the foreground it exits non-zero and says so
instead of claiming success. Clicking the app once and retrying is the usual
fix.

`resize` sets the **client area** — the part you can screenshot, without the
title bar and borders — to exactly `<width>x<height>` physical pixels, then
prints the geometry it ended up with:

```text
id: 131072
bounds: x=120 y=140 width=816 height=639
client_size: 800x600
```

The window manager can refuse a size (a window larger than the screen, or one
with a fixed size); `resize` then exits non-zero and reports the client size the
window actually kept, so a later screenshot is never silently the wrong size.

### Capture a screenshot

```bash
gentle-view screenshot 131072                  # a PNG in the temporary directory
gentle-view screenshot 131072 -o shot.png      # a PNG at a path you choose
gentle-view screenshot 131072 --frame          # the whole window, title bar included
gentle-view screenshot 131072 --json           # path, width, height, window_id, frame
```

`screenshot` asks Windows Graphics Capture for the window, which is what makes it
work **while the window is behind other windows**: an agent can drive an app
without bringing it to the front and taking the focus from what you are doing.
The capture stays in memory as pixels and is written as one PNG, so the same
capture feeds the MCP server later. Text output is the file and its size:

```text
path: C:\Users\you\AppData\Local\Temp\gentle-view-screenshot-8123-1734567890123-0.png
width: 800
height: 600
```

Without `-o` the file gets a unique name in the system temporary directory, and
the path is printed so you can open or attach it.

By default the picture is the **client area** only: the part the app draws
itself, which for a GPUI app includes its own title bar. That is the area
`resize` controls, so `gentle-view resize 131072 800x600` followed by
`screenshot` gives an 800x600 PNG — a size a base-vs-head comparison can diff.
`--frame` keeps the whole window as Windows composes it, title bar and borders
included. `--timeout` (10 seconds by default) bounds the wait for a frame.

What does not work, and why:

- **A minimized window cannot be captured.** Windows Graphics Capture only draws
  a window while it is on screen, so `screenshot` exits non-zero and tells you to
  bring the window back with `gentle-view focus <id>`, instead of writing a black
  image.
- **The mouse cursor and the yellow capture border** are turned off where Windows
  allows it, and hiding them needs a capability an unpackaged program may not
  hold. When Windows refuses, the PNG is still written and the refusal is
  reported on stderr (and in a `warnings` array of `--json`).
- **Older Windows 10 builds** (before version 2004) always keep the yellow
  border; there is no way to hide it there.

### Type, press keys and use the mouse

```bash
# Type Unicode text: accents, emoji and any other character arrive as they are,
# whatever the keyboard layout of the machine is.
gentle-view type 131072 "hola ñandú 🚀"

# One shortcut, by virtual key: ctrl+s is the S key on any layout.
gentle-view key 131072 ctrl+shift+p

# A sequence of shortcuts, pressed in that order.
gentle-view key 131072 "ctrl+k ctrl+s"

# A command palette flow: open it, type the command, run it.
gentle-view key 131072 ctrl+shift+p
gentle-view type 131072 "Change Theme"
gentle-view key 131072 enter

# Mouse: a client point, a button and how many clicks, a hover, a drag, the wheel.
gentle-view click 131072 420 180
gentle-view click 131072 420 180 --button right --count 2
gentle-view hover 131072 420 180
gentle-view drag 131072 100 400 600 400
gentle-view scroll 131072 -3                 # three notches down, at the middle
gentle-view scroll 131072 -3 --at 420 180    # ... at a client point
```

Every input command prints what it sent and, with `--json`, one object that
describes it (`action`, `window_id`, the text or the point, the button, the
count, `delivery`).

`type` sends the text as Unicode code units, so no keyboard layout can change
what arrives, and a newline types **Enter**. `key` addresses the key by
virtual-key code: a letter `a`-`z` or a digit `0`-`9` is the same physical key on
every layout (`ctrl+s` is `VK_S` on a Spanish keyboard too). The modifiers are
`ctrl` (`control`), `shift`, `alt` and `win` (`super`, `meta`); the named keys
are `enter`, `esc` (`escape`), `tab`, `space`, `backspace`, `delete`, `insert`,
`home`, `end`, `pageup`, `pagedown`, `up`, `down`, `left`, `right` and `f1` to
`f24`. Names are case-insensitive, and an unknown name exits non-zero with the
list of valid ones.

A single other character (a punctuation key such as `/`, `,`, `.`, `-`, `[` or
`ñ`) has no fixed key: `key` resolves it with the keyboard layout of the
**target window** (`VkKeyScanExW`), so the app receives that character, plus the
`shift`, `ctrl` or `alt` that layout needs for it. Pointing at the character is
therefore reliable; the same chord can be a different physical key on a machine
with another layout.

### Every coordinate is a pixel of a screenshot

`click`, `hover`, `drag` and `scroll --at` take **client-area physical pixels**:
`(0, 0)` is the top-left corner of the client area and `(width - 1, height - 1)`
its bottom-right corner — exactly the pixels a default `screenshot` of that
window shows, so an agent can point at what it saw:

```bash
gentle-view screenshot 131072 -o before.png   # an 800x600 PNG of the client area
gentle-view click 131072 400 300              # the middle pixel of that PNG
```

A point outside the client area is rejected before anything is sent, with a
message that says how large the client area is. `scroll` uses the middle of the
client area when `--at` is missing and prints the point it scrolled at. The
target app must be DPI aware for its own messages to carry those same numbers;
GPUI apps are, and so is `examples/test_window.rs`.

### Input never lands in another app

By default every input command brings the window to the foreground with the same
logic as `focus`, **checks that it really is the foreground window**, and only
then sends the input. When another window keeps the foreground the command exits
non-zero without sending anything: typing into whatever app you are working in
would be worse than an error. A mouse command also refuses a client point that
another window covers, for the same reason.

`--no-focus` (experimental) is the alternative: it posts the input messages
(`WM_KEYDOWN`, `WM_KEYUP`, `WM_CHAR`, `WM_MOUSE*`, `WM_MOUSEWHEEL`) straight to
the window, so the foreground window, the mouse cursor and your own input stay
where they are. Whether an app reacts depends on how it reads its input —
keyboard state read with `GetKeyState` does not move, for example — and it is not
validated on GPUI yet. Prefer the default delivery whenever the focus may move.

## Tests

```bash
cargo test
```

The unit, CLI and MCP tests run anywhere: `tests/mcp.rs` starts
`gentle-view mcp` and speaks the protocol over its standard input and output,
like an MCP client does. The desktop tests (`tests/desktop.rs`) need an
interactive Windows desktop: they start `examples/test_window`, a bare Win32
window, and drive it with the real `gentle-view` binary, through the command
line and through the MCP tools.

> **They send real keyboard and mouse input to the desktop and take the focus
> for the window they drive, so do not type or click while they run.**

Every test kills the app it started, even when it fails, every `gentle-view` call
has a 60 second deadline, and the group runs one test at a time because a desktop
has one foreground window and one mouse cursor. A headless machine skips the
group: `cargo test --test cli`, or `cargo test -- --skip desktop_`.

## Roadmap

Windows, in order:

1. `tree`: read the UI Automation accessibility tree, and click elements by
   selector instead of by pixel.
2. Validate on a GPUI app what only a bare Win32 window has shown so far: input,
   capture and the experimental `--no-focus` delivery.

After that:

3. Scenarios and a base-vs-head visual diff for PR review.
4. Linux (X11) and then macOS, behind the same `Backend` trait.

## License

MIT. See [LICENSE](LICENSE).

<a href="https://github.com/Gentleman-Programming/gentle-ai">
  <img width="220" src="https://raw.githubusercontent.com/Gentleman-Programming/gentle-ai/main/docs/assets/brand/built-with-gentle-ai.png" alt="Built with Gentle-AI" />
</a>
