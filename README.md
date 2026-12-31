# gentle-view

**Inspect, drive and capture Windows desktop apps without modifying them.**
Use the CLI or an MCP client to inspect a GPUI window, interact with its
controls and capture the result. For pull request review, the source build
can replay the same steps on two revisions and highlight changed pixels.

[Install](#install-humans) · [MCP setup](#register-the-mcp-server) · [CLI reference](#usage) · [Input safety](#how-input-checks-focus) · [Release notes](CHANGELOG.md)

## Status

| Windows x64 | What to use |
|---|---|
| [Published release: v0.1.0](https://github.com/Mayloparra24/gentle-view/releases/tag/v0.1.0) | Launch, list, focus, resize and capture windows; send input and inspect UI Automation elements from the CLI or MCP. |
| [Current source](#build-from-source) (unreleased) | Adds CLI-only [scenarios](docs/scenarios.md), [cooperative clicks](docs/cooperate.md) and [PNG comparison](docs/visual-diff.md), plus expanded diagnostics and stricter input checks. |

The reference below describes the current source. Check `gentle-view --help`
for your installed commands. **Upgrading from v0.1.0?** Background shortcuts
are now restricted to Ctrl+A on a native Edit control. See
[how input checks focus](#how-input-checks-focus) before replaying scripts.

## Capture your first window

On Windows 10 (1903+) or Windows 11 x64, download the Windows x64 ZIP from
[v0.1.0](https://github.com/Mayloparra24/gentle-view/releases/tag/v0.1.0).
Extract it and open PowerShell in the folder containing `gentle-view.exe`.
Open a test app on your interactive desktop and leave it unminimized.

```powershell
.\gentle-view.exe --version
.\gentle-view.exe doctor
.\gentle-view.exe windows
```

Find the app by title and process. Replace `131072` with its current **id**,
not its pid. Choose a new output path.

```powershell
.\gentle-view.exe screenshot 131072 -o first.png
```

Open `first.png` to check the client area against the dimensions printed by
the command. Capture works behind other windows. If you need to find a
control, [inspect the tree](#read-the-accessibility-tree-and-act-on-an-element):
what you can select depends on what the app exposes.

> **Use a test desktop for input.** Foreground commands can move the real
> pointer and send keys to another app if focus changes. Leave the desktop
> alone during input. Check screenshots for sensitive information before sharing.

## Compare two revisions

**Source CLI only.** From a trusted checkout, build with
`cargo build --bins --examples` and follow the [PR capture guide](docs/visual-pr.md)
to launch a fresh controls fixture from each reviewed revision. Use the same
theme, scaling and fonts. Substitute the two window IDs below and use fresh
output paths. The [scenario](examples/visual-scenario.json) invokes **Save**,
waits for **Saved** and captures that state at 640×480 physical pixels.

```powershell
$gv = ".\target\debug\gentle-view.exe"
& $gv scenario 131072 examples/visual-scenario.json --capture-dir base --size 640x480 --json
& $gv scenario 262144 examples/visual-scenario.json --capture-dir head --size 640x480 --json
& $gv diff base/saved.png head/saved.png --output diff.png --tolerance 5 --json
```

`diff.png` is a transparent mask. A pixel turns magenta if any RGBA channel
changes by **more than 5**. Compare equal-size RGBA8 PNGs; no desktop is
needed for this step. Differences still exit 0. Use `changed_pixels` or
`changed_percent` for your own review policy. See the [diff guide](docs/visual-diff.md)
for limits and errors.

For a linked report instead, run the [PowerShell example](docs/visual-pr.md#compare-and-read-the-report)
on fresh captures **before** creating a mask. It uses tolerance 0 and writes
`diff.png`, `report.md` and `result.json`. The guide includes optional GitHub
Actions steps, not an installed workflow.

## Requirements

- Windows 10 (1903 or newer) or Windows 11. Linux (X11) and macOS are not
  supported yet.
- Nothing else to run it: the releases are prebuilt for
  `x86_64-pc-windows-msvc`, so no Rust toolchain and no Visual Studio are
  needed.
- Node.js 18 or newer only if you install through npm (`npx` /
  `npm install -g`). The PowerShell installer needs PowerShell 5.0 or newer,
  which Windows 10 already ships.
- A target app: any GPUI desktop application, built as a normal binary.
- To [build from source](#build-from-source): Rust installed with
  [rustup](https://rustup.rs) on the **MSVC** toolchain
  `x86_64-pc-windows-msvc`, the rustup default host on Windows; Visual Studio
  Build Tools with the "Desktop development with C++" workload, which provides
  `link.exe`; and `cargo` on `PATH`. The `windows-gnu` toolchain is **not
  supported**: linking fails with
  `error calling dlltool 'dlltool.exe': program not found` unless MinGW binutils
  are installed on `PATH`.

## Install (humans)

Use the [ZIP walkthrough](#capture-your-first-window) for v0.1.0 or the
[PowerShell installer](#powershell-installer) for the latest GitHub release.
The npm route requires a matching package on the registry. To try unreleased
commands, [build from source](#build-from-source).

### npm / npx

Node.js 18 or newer is the only requirement. To try it without installing
anything permanently:

```bash
npx -y gentle-view --version
npx -y gentle-view doctor
```

To keep the command on `PATH`:

```bash
npm install -g gentle-view
gentle-view --version
```

The package carries no binary of its own: on install it downloads the
`x86_64-pc-windows-msvc` zip of its own version from the GitHub Release and
exposes `gentle-view` as its command, so `npx -y gentle-view <command>` and a
global `gentle-view <command>` are the same program. An offline machine cannot
install it this way.

### PowerShell installer

```powershell
powershell -ExecutionPolicy ByPass -c "irm https://github.com/Mayloparra24/gentle-view/releases/latest/download/gentle-view-installer.ps1 | iex"
```

The script fetches the same zip, installs `gentle-view.exe` into
`%CARGO_HOME%\bin` (`%USERPROFILE%\.cargo\bin` when `CARGO_HOME` is unset), the
directory `cargo install` uses, and adds it to the user `PATH` when it is
missing. Open a new shell, then verify:

```powershell
gentle-view --version
gentle-view doctor
```

### Register the MCP server

`gentle-view mcp` is a stdio MCP server, so any MCP client can run it: the
command is `npx` with the arguments `-y gentle-view mcp`, or the command
`gentle-view` with the argument `mcp` once the CLI is installed globally. Each
client stores that in its own file or command.

**Claude Code**

```bash
claude mcp add --transport stdio gentle-view -- npx -y gentle-view mcp
```

**OpenAI Codex CLI**, in `~/.codex/config.toml` (or
`codex mcp add gentle-view -- npx -y gentle-view mcp`)

```toml
[mcp_servers.gentle-view]
command = "npx"
args = ["-y", "gentle-view", "mcp"]
```

**Cursor**, **VS Code / GitHub Copilot** (`.cursor/mcp.json`; `.mcp.json` at the
workspace root, or `~/.copilot/mcp-config.json` for Copilot) and most other
clients that keep an `mcpServers` object

```json
{
  "mcpServers": {
    "gentle-view": {
      "type": "stdio",
      "command": "npx",
      "args": ["-y", "gentle-view", "mcp"]
    }
  }
}
```

**Gemini CLI**, in `settings.json` (its entries have no `type` field)

```json
{
  "mcpServers": {
    "gentle-view": {
      "command": "npx",
      "args": ["-y", "gentle-view", "mcp"]
    }
  }
}
```

**OpenCode**, in `opencode.json`

```json
{
  "mcp": {
    "servers": {
      "gentle-view": {
        "type": "local",
        "command": ["npx", "-y", "gentle-view", "mcp"]
      }
    }
  }
}
```

**Pi**, user-level in `~/.pi/agent/mcp.json` (add `-l` to write the project's
`.pi/mcp.json`, which Pi reads only in a trusted project). The file uses the
same `mcpServers` shape as Gemini CLI above.

```bash
pi mcp add gentle-view -- npx -y gentle-view mcp
pi mcp list   # connects and lists the tools
```

**Gentle Shell** runs Pi's `mcp` command against its own home
(`~/.gentle-shell/agent/mcp.json` by default), which is separate from Pi's, so
register it there too if you use Gentle Shell:

```bash
gentle-shell mcp add gentle-view -- npx -y gentle-view mcp
gentle-shell mcp list
```

Any other client takes the same command and arguments in its own MCP
configuration. The server adds no state of its own, so there is nothing else to
set.

### Build from source

To use the current checkout, run `cargo install --path . --locked` from its
root with the MSVC prerequisites above. For installation from the default
GitHub branch instead, first check
which toolchain you are on:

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
   - Require Windows x64 (Windows 10 1903+ or Windows 11); otherwise stop.
   - On Linux or macOS, stop here and report that the platform is unsupported.

2. Install the prebuilt binary. npm first.
   - Run `node --version`. If it prints v18 or newer, run:
     `npm install -g gentle-view`
   - If Node.js is missing or older, use the PowerShell installer instead:
     `powershell -ExecutionPolicy ByPass -c "irm https://github.com/Mayloparra24/gentle-view/releases/latest/download/gentle-view-installer.ps1 | iex"`
   - If a package or download is unavailable, report the exact error and ask
     before switching to the GitHub source build in step 5. It may include
     unreleased changes.

3. Verify the install.
   - Run: `gentle-view --version`
     Expected output: `gentle-view <version>`, for example `gentle-view 0.1.0`.
     If the command is not found, open a new shell, or run
     `npx -y gentle-view --version`.
   - Run: `gentle-view doctor --json`
     Expected: one JSON object with the keys `os`, `arch`, `backend` and
     `capabilities`. On Windows, `os` is "windows" and `backend` is "windows".
     `window_listing`, `launch`, `window_control`, `capture`, `input` and
     `accessibility` all report "implemented".

4. Register the MCP server in the client you are running in, so the app can be
   driven with tools instead of shell commands.
   - It is a stdio server: the command is `npx` and the arguments are `-y`,
     `gentle-view` and `mcp`. With the CLI on PATH the command is `gentle-view`
     and the argument is `mcp`.
   - Claude Code: `claude mcp add --transport stdio gentle-view -- npx -y gentle-view mcp`
   - OpenAI Codex CLI: `codex mcp add gentle-view -- npx -y gentle-view mcp`
   - Cursor: in `.cursor/mcp.json`, under `mcpServers`, the entry
     `"gentle-view": { "type": "stdio", "command": "npx", "args": ["-y", "gentle-view", "mcp"] }`
   - VS Code / GitHub Copilot: the same `mcpServers` entry in `.mcp.json` at the
     workspace root, or in `~/.copilot/mcp-config.json`
   - Gemini CLI: the same entry without `type`, under `mcpServers` in
     `settings.json`
   - OpenCode: in `opencode.json`,
     `"mcp": { "servers": { "gentle-view": { "type": "local", "command": ["npx", "-y", "gentle-view", "mcp"] } } }`
   - Any other client: the same command and arguments in its own MCP config.
   - Do not install a wrapper, a proxy or a different server for this: the CLI
     serves it with its own `mcp` subcommand.

5. Fallback, only with approval after step 2 failed: build from source.
   - Run `rustc --version` and `cargo --version`. If either is missing, install
     Rust with `winget install --id Rustlang.Rustup`, open a new shell and
     re-run.
   - Run: `rustup show`
     The active toolchain and `Default host` must be `x86_64-pc-windows-msvc`.
     If the active toolchain ends in `-gnu`, run
     `rustup toolchain install stable-msvc` and add `+stable-msvc` to the cargo
     command below. The `windows-gnu` toolchain is not supported: it fails with
     `dlltool.exe: program not found`.
   - Run: `cargo install --git https://github.com/Mayloparra24/gentle-view --locked`
     (or `cargo +stable-msvc install ...` after switching toolchains). The
     install takes a few minutes; a nonzero exit code is a failure.
   - If it stops with `link.exe not found`, install the Visual Studio C++ build
     tools, open a NEW shell, and repeat:
     `winget install --id Microsoft.VisualStudio.2022.BuildTools --override "--quiet --wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"`
   - Then repeat step 3.

6. If any step failed, report back with:
   - the exact command you ran,
   - its exit code,
   - the full error output,
   - the output of `node --version` (or that it is missing),
     `rustc --version`, `cargo --version` and `rustup show`.
   Do not retry with a different tool, a fork or a manual `git clone`; report
   the failure instead.
```

## Use it from an AI agent (MCP)

`gentle-view mcp` serves window tools over stdio using the
[Model Context Protocol](https://modelcontextprotocol.io). An agent receives
screenshots as images. Run `doctor`, `scenario`, `cooperate` and `diff` from
the CLI, not as MCP tools.

Register it once, in whatever client you use: every client that speaks stdio
MCP runs the same server. The command is `npx` and the arguments are `-y`,
`gentle-view` and `mcp`, so a client whose configuration takes a command and its
arguments needs nothing else. [Register the MCP server](#register-the-mcp-server)
above has the exact snippet for Claude Code, Codex, Cursor, Copilot, Gemini CLI
and OpenCode.

The MCP server adds no state of its own: it starts when the client starts it and
drives whatever window you point it at, so there is nothing else to configure.
`gentle-view doctor` reports it as `mcp_server: stdio`.

Use the same window IDs as the CLI, with these tool names and JSON arguments:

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
| `get_tree` | Read the accessibility tree: roles, names, automation ids, class names, enabled/focused/offscreen, values and client-area bounds |
| `find_elements` | Every element a selector matches, with its bounds |
| `click_element` | Click the middle of the element a selector matches (`nth` when several match) |
| `invoke_element` | Press the element a selector matches through its Invoke pattern, without the mouse |

Every coordinate and size is the same physical pixel of a screenshot of the
window's client area, exactly as in the command line. The input tools also take
`no_focus` for the background delivery described below, and `screenshot` takes
`frame` for the whole window and `save_path` to also write the PNG where you can
open it later.

A review of one change, as the agent calls it:

```text
1. list_windows   {"title": "gentle-shell"}          → the window id, or
   launch         {"program": "C:\\path\\to\\app.exe"}
2. resize         {"window_id": 131072, "size": "1280x720"}
3. screenshot     {"window_id": 131072}              → the image, 1280x720
   get_tree       {"window_id": 131072}              → the elements and their bounds
4. click_element  {"window_id": 131072, "selector": "button[name=\"Save\"]"}
   click          {"window_id": 131072, "x": 420, "y": 180}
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

Use the global `--json` flag for machine-readable command results (one object,
or an array for `windows`). The `mcp` server uses its own stdio protocol.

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
  accessibility: implemented
scope: Backend support only; desktop session and target window not checked.
next steps:
  window listing: Run `gentle-view windows` on the interactive desktop to find the target id.
  launch: Check the program path and run `gentle-view launch -- <program>`.
  focus/resize: Use the current window id for `gentle-view focus <id>` or `resize`.
  capture: Restore a minimized window before running `gentle-view screenshot <id>`.
  input: For foreground input, keep the target uncovered and leave the desktop alone.
  accessibility: Run `gentle-view tree <id>` to check which controls the app exposes.
```

`doctor` sends no input. `implemented` means the backend provides the operation,
not that the desktop is unlocked or a particular app will accept it. For example,
if a selector fails, inspect the target with `gentle-view tree <id>` even when
accessibility is implemented.

`doctor --json` includes the same `scope` and a `next_step` alongside each
capability's `name` and `status`. An unsupported capability reads
`not implemented yet` in text and `not_implemented_yet` in JSON. Run the flow on
an interactive Windows desktop. A successful report exits `0` even when a
capability is unsupported, so check `status` before relying on it.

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
work **while the window is behind other windows** without taking focus.
That applies to capture, not to foreground input.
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

Each scroll axis accepts **−273 to 273 notches** with or without `--no-focus`.
Windows delivers the wheel distance as a signed 16-bit value in both modes.
If either axis exceeds its limit, neither is sent and the command does not
take focus or move the cursor.

### How input checks focus

By default, input brings the window to the foreground and waits for keyboard
focus in that window or a child. Before each cursor move and each batch of
events, it checks both again. Only the first chord of a key sequence takes
focus; later chords stop rather than take it back. Mouse commands also reject
covered points.
If a check fails, the command stops with an error. Earlier events may already
have arrived; a drag still attempts to release the button it pressed.

**The check and delivery are not atomic.** Focus or the pointer can still
change between them, and Windows may deliver input to another app. Leave the
desktop alone while commands run.

With `--no-focus` (experimental), typing and pointer commands still post
messages directly to the window. Whether an app reacts depends on how it reads
input. Posted keys cannot reliably simulate held modifiers: a GPUI app may
insert a bare letter instead of firing a binding.

**Background `key` accepts only one Ctrl+A on an explicit native Windows Edit
HWND.** MCP `press_keys` takes that same decimal handle as `window_id`, with
`"chords": "ctrl+a", "no_focus": true`. Use the control itself, not its parent
from `windows` or `list_windows`. We never infer an inactive window's focused
child. Other keys, sequences, GPUI targets and RichEdit controls are rejected
without sending keys or falling back to foreground input.

Success (`delivery: edit-select-all`) means Windows reported a full selection
after `EM_SETSEL`, not that an app shortcut ran. The check compares `EM_GETSEL`
with the text length without reading the text. Empty fields and lengths above
65,535 UTF-16 units cannot be verified this way and are rejected. A timeout or
failed verification is an error; the selection may already have changed.

**Two-window check** (PowerShell, interactive Windows desktop). Build the CLI
and fixture with `cargo build --bins --examples`. Run this block together and
leave the desktop alone until it finishes:

```powershell
Add-Type -Name Controls -Namespace Demo -MemberDefinition @'
[System.Runtime.InteropServices.DllImport("user32.dll")]
public static extern System.IntPtr GetDlgItem(System.IntPtr parent, int id);
'@
$gv = ".\target\debug\gentle-view.exe"
$fixture = ".\target\debug\examples\test_window.exe"
$back = (& $gv launch --json -- $fixture --controls Behind | ConvertFrom-Json).window.id
$edit = [Demo.Controls]::GetDlgItem([IntPtr]$back, 1003).ToInt64()
if (!$edit) { throw "No Edit control" }
& $gv click $back 50 55
& $gv type $back behind
$front = (& $gv launch --json -- $fixture --controls Front | ConvertFrom-Json).window.id
& $gv click $front 50 55
& $gv type $front front
& $gv key $edit ctrl+a --no-focus
& $gv key $edit ctrl+shift+p --no-focus  # unsupported, no p
```

Front should still have the caret and contain `front`. The inactive selection
may be hidden. To check both controls' text and selection, keyboard focus,
cursor and modifiers programmatically through both CLI and MCP, run
`cargo test --test desktop desktop_no_focus_select_all`. Close the manual
fixtures when done.

### Read the accessibility tree and act on an element

```bash
# The tree of a window as an indented outline: one line per element
gentle-view tree 131072

# The same tree as nested JSON, and limited so a huge app cannot flood the answer
gentle-view tree 131072 --json
gentle-view tree 131072 --depth 3 --max-nodes 500

# Every element a selector matches, with its bounds
gentle-view find 131072 'button[name="Save"]'

# Click the middle of the matched element, or press it through UI Automation
gentle-view click 131072 --selector 'button[name="Save"]'
gentle-view invoke 131072 'button[name="Save"]'
```

`tree` reads the window with **UI Automation**, the same tree a screen reader
sees. Each line is one element, with the role (control type), the name, the
automation id, the class name, whether it is enabled, focused or offscreen, its
value when the element has a Value pattern, and its bounds:

```text
Window "gentle-view controls manual" class=gentle_view_test_window enabled focused bounds: x=-9 y=-38 width=658 height=527
  Button "Save" automation_id=1001 class=Button enabled bounds: x=8 y=8 width=88 height=26
  Button "Cancel" automation_id=1002 class=Button enabled bounds: x=104 y=8 width=88 height=26
  Edit automation_id=1003 class=Edit enabled value="" bounds: x=8 y=44 width=184 height=24
  CheckBox "Enable" automation_id=1004 class=Button enabled bounds: x=8 y=76 width=120 height=24
  TitleBar enabled value="gentle-view controls manual" bounds: x=20 y=-35 width=620 height=35
    MenuBar "Sistema" automation_id=MenuBar enabled bounds: x=0 y=-29 width=28 height=28
      MenuItem "Sistema" enabled bounds: x=0 y=-29 width=28 height=28
    Button "Minimizar" enabled bounds: x=462 y=-37 width=60 height=37
    Button "Maximizar" enabled bounds: x=522 y=-37 width=59 height=37
    Button "Cerrar" enabled bounds: x=581 y=-37 width=60 height=37
```

The title bar is part of the tree too, which is why its bounds are negative: they
are above the client area, and a click there is rejected as outside it.

`--json` prints the same tree nested in `children`, next to `nodes` and
`truncated`. **A read that a limit cut off is reported, never silent**: the text
output ends with `truncated: true (...)` and the JSON says `"truncated": true`,
so a missing element is never mistaken for an element the app does not expose.
`--depth` (8 by default) bounds how deep the read goes and `--max-nodes` (2000
by default) how many elements it keeps; `find`, `click --selector` and `invoke`
take the same two limits for the search they do.

The bounds are **client-area physical pixels**: the same pixels a `screenshot`
of that window shows and the coordinates `click` takes, so a node can be clicked
by its own rectangle even without a selector.

#### Selector grammar

| Selector | Matches |
|---|---|
| `button` | every element whose role is `button` |
| `button[name="Save"]` | every button named `Save` |
| `[name="Save"]` | any element named `Save` |
| `[automation_id="1001"]` | any element with that automation id |
| `window >> button` | every button inside a window element |
| `window >> pane >> edit` | every edit inside a pane inside a window element |

A role is the control type name of the tree, matched **ignoring case** (`button`
and `Button` are the same thing). `name` and `automation_id` are matched
**exactly**, so `[name="save"]` does not match `Save`. A step can carry both
(`button[name="Save"][automation_id="1001"]`), and `>>` matches only elements
*inside* the step before it. Only `name` and `automation_id` exist; any other
attribute is rejected with a message that says so.

`find` prints one line per match and exits non-zero when nothing matches,
listing what the tree does hold. `click --selector` and `invoke` need exactly one
match: with several they exit non-zero, list every candidate with its index and
ask for `--nth <index>`. Without `--selector`, `click` keeps taking a client
point exactly as before.

`click --selector` sends a **real mouse click at the middle of the element**,
through the same path as `click x y`: the window is brought to the foreground,
proven to be there, and the point is proven not to be covered by another window.
`invoke` instead presses the element through its UI Automation **Invoke
pattern**, which needs no mouse, no cursor and no foreground window; an element
that has no Invoke pattern is an error that says to click it instead.

What a tree holds depends on how much the target app annotates, which this tool
cannot change:

- A **GPUI app built with AccessKit** (zed#56065 added it) exposes its widgets as
  real elements: roles, names and bounds a selector can drive. Measured on a
  real GPUI app at zed revision `1d029c5` in
  [`docs/spikes/windows.md`](docs/spikes/windows.md): the widgets are all there,
  and `invoke` presses them through their Invoke pattern.
- A GPUI build **without** AccessKit exposes only what its windowing layer
  annotates, which may be a single pane: `tree` then prints one line and no
  selector matches anything. That case is not measured yet.
- A Win32 or WinUI app exposes its controls and even the title-bar buttons of its
  window, so a bare `button` matches those too: write a `name` when the role
  alone matches more than you meant.

## Tests

```bash
cargo test
```

The unit, CLI and MCP tests need no interactive desktop: `tests/mcp.rs` starts
`gentle-view mcp` and speaks the protocol over its standard input and output,
like an MCP client does. The desktop tests (`tests/desktop.rs`) need an
interactive Windows desktop: they start `examples/test_window`, a bare Win32
window, and drive it with the real `gentle-view` binary, through the command
line and through the MCP tools.

> **They send real keyboard and mouse input to the desktop and take the focus
> for the window they drive, so do not type or click while they run.**

Every test kills the app it started, even when it fails, every `gentle-view` call
has a 60 second deadline, and the group runs one test at a time because a desktop
has one foreground window and one mouse cursor. On a headless machine, skip the
group: `cargo test --test cli`, or `cargo test -- --skip desktop_`.

CI (`.github/workflows/ci.yml`) runs on every pull request and on `main`, on a
Windows runner: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`
and `cargo test --lib --test cli --test mcp`. The desktop tests are not part of
CI; run them locally before a change that touches windows, capture or input.

Before release, also repeat the [Windows GPUI spike](docs/spikes/windows.md)
on an interactive desktop with [the GPUI fixture](fixtures/gpui-fixture).
Launch the fixture, verify typing, a shortcut and a click in the app, then
compare client screenshots before and after covering the window. Record the
build, observed input and capture results, and any failures or skipped checks.

## Roadmap

[Scenarios](docs/scenarios.md) and [visual PR review](docs/visual-pr.md) are
available from source. The [Windows GPUI spike](docs/spikes/windows.md)
records what was tested; locked sessions and powered-off monitors remain
unverified. Linux (X11) and macOS are future targets, not supported backends.

## License

MIT. See [LICENSE](LICENSE).

<a href="https://github.com/Gentleman-Programming/gentle-ai">
  <img width="220" src="https://raw.githubusercontent.com/Gentleman-Programming/gentle-ai/main/docs/assets/brand/built-with-gentle-ai.png" alt="Built with Gentle-AI" />
</a>
