# Replay a window scenario

Run `gentle-view scenario <ID> <FILE> [--capture-dir <DIR> --size <WIDTHxHEIGHT>] [--json]`.
Supply the decimal window ID
(HWND) from `gentle-view windows` each time. The file cannot change targets.
Review it before running: `invoke` can change the application.

## Try the controls fixture twice

On an interactive Windows desktop, build with `cargo build --bins --examples`.
From the repository root in PowerShell:

```powershell
Start-Process .\target\debug\examples\test_window.exe -ArgumentList '--controls'
.\target\debug\gentle-view.exe windows --title 'gentle-view test window'
# Replace 131072 with the ID of the new window.
.\target\debug\gentle-view.exe scenario 131072 examples/scenario.json --json
```

[The example](../examples/scenario.json) waits for **Save**, checks for **Cancel**,
invokes **Save**, waits for **Saved** to appear and **Save** to disappear, then
checks **Saved** again. Names match exactly: `Saved` does not match `Save`.
Success exits 0 and reports the window and step count, for example
`{"window_id":131072,"steps":6}`. Close the fixture and repeat with a fresh
window and its current ID. The original window has already changed state.

## Capture the same state on two revisions

Start a fresh `--controls` fixture as above and use its ID:

```powershell
.\target\debug\gentle-view.exe scenario 131072 examples/visual-scenario.json --capture-dir base --size 640x480 --json
```

[The visual example](../examples/visual-scenario.json) waits for **Save**, invokes
it, waits for **Saved**, then writes `base/saved.png`. Repeat on the other
revision with a fresh window, its ID and `--capture-dir head`. Keep the same
scenario and size. The JSON summary counts the screenshot as a step.
[Compare the two PNGs](visual-diff.md) to review what changed.

A `screenshot` step requires both flags. The runner checks all names and output
paths before touching the window and creates the directory if needed. It resizes
the client area once before the first action, in physical pixels. A refused size
or a capture with different dimensions fails the run. It never replaces a file.

Use 1–251 ASCII letters, digits, underscores or hyphens for `name`, without a
path or extension. Names must be unique ignoring case. Windows device names
(`CON`, `PRN`, `AUX`, `NUL`, `COM0`–`COM9`, `LPT0`–`LPT9`) are invalid.

## File format

Use a nonempty UTF-8 JSON array. Every object requires `action`. All actions
except `screenshot` also require `selector`.
Use the same [selector syntax as `find`](../README.md#read-the-accessibility-tree-and-act-on-an-element),
escaping quotes in JSON, for example `"button[name=\"Save\"]"`.

| `action` | Other required fields | Behavior |
| --- | --- | --- |
| `wait` | `state`, `timeout_ms` | Check immediately, then poll a fresh tree until the state matches or time runs out. |
| `assert` | `state` | Check once, without retrying. |
| `invoke` | None | Press one unambiguous match through UI Automation's Invoke pattern, without a mouse fallback. |
| `screenshot` | `name` | Save the current client area as `<DIR>/<name>.png`. |

`state` is `present` (at least one match) or `absent` (no matches in a complete
tree). Reads use the default `find` limits. A truncated tree cannot prove
absence; a failed read stops the run. `timeout_ms` is an integer from 0 to
4294967295. Zero allows only the immediate check. A monotonic clock bounds
polling, not a synchronous backend call already in progress.

The runner validates all steps and selectors before acting. Unknown, duplicate
or missing fields fail validation. A step failure exits 1, reports the one-based
step and cause on stderr and skips all later actions. Earlier actions are not
undone. For example, change the second step's selector to `button[name=\"Missing\"]`
in a copy and run it against fresh controls. Save stays unchanged and stderr reads:

```text
gentle-view: step 2: assertion failed: expected button[name="Missing"] to be present
```
