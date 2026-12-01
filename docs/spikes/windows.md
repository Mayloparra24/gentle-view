# Windows spike: a real GPUI app

This spike answers the question the rest of the Windows feature left open: does
`gentle-view`'s Windows layer — Windows Graphics Capture, `SendInput`,
`PostMessage` and UI Automation — actually work against a real, unmodified GPUI
app, and how far does it go? Everything below was observed on the machine
described under [environment](#environment); nothing is inferred from the Win32
test window the automated tests already use, and nothing is claimed that was not
run.

The app under test is [`fixtures/gpui-fixture`](../../fixtures/gpui-fixture), a
tiny standalone GPUI binary in the repository. It carries no `gentle-view` code:
it is an ordinary app that depends on GPUI from zed at the revision that brought
AccessKit in, and it annotates every widget with a role and a name so that a
screenshot and an accessibility tree can show what arrived.

A second app was driven the same way afterwards: the real `gentle-shell-gpui`
release build this feature exists for, reported under
[Real app: gentle-shell-gpui](#real-app-gentle-shell-gpui). The per-capability
results below are the fixture's; the real app's are in that section, because its
tree is far less complete and the difference decides how a scenario is written.

> Locked session and monitor off (log entry L15) could not be tested by an agent:
> a locked session cannot be unlocked from inside it, and turning the monitor off
> takes the screen away from the person running the machine. Both are written up
> as a [manual procedure](#pending-manual-checks) and their results are **pending**.

## Environment

| | |
|---|---|
| OS | Microsoft Windows, version `10.0.26320.10022` (Windows 11 family), x86_64 |
| Display | 125% scale factor; GPUI's own request of a 720x460 logical window became a 900x575 physical client area |
| Rust | `rustc 1.98.0 (88d9e12ae 2026-08-18)`, `cargo 1.98.0 (797e8a9bc 2026-08-05)`, toolchain `stable-x86_64-pc-windows-msvc` |
| GPUI | zed `1d029c5ff5654fb1b1e8caf4462993c8ee13a133`, the merge of zed PR #56065 (AccessKit), with `accesskit 0.24.0` and `accesskit_windows 0.32.1` from zed's workspace |
| `gentle-view` | `target/debug/gentle-view.exe`, the debug build of the crate at commit `3da0e0a` (T5) |
| Fixture build | `cargo +stable-x86_64-pc-windows-msvc build` in `fixtures/gpui-fixture`: 418 crates compiled, `Finished dev profile ... in 5m 33s` |

The fixture and `gentle-view` are both debug builds. Timings below are therefore
pessimistic for a release build.

## Results per capability

| Capability | Verdict | Evidence |
|---|---|---|
| Launch, then list the window | **works** | `launch` printed the window after 491 ms; `windows --title` printed the same id, pid, `gpui-fixture.exe` and title |
| Set the client area to an exact size | **works** | `resize 2688314 800x600` printed `client_size: 800x600`; the frame became 818x647 |
| Screenshot, client area only | **works** | 800x600 PNG, content only: no OS title bar, no borders |
| Screenshot `--frame` | **works** | 802x639 PNG, including the OS title bar with the min/max/close buttons |
| Screenshot while the window is covered | **works** | The fixture fully covered by a maximized Notepad: the PNG matched the uncovered one except 54 pixels in the last 9 rows |
| Screenshot while the window is not foreground | **works** | Same result: capture does not need the foreground window |
| Timing of the first frame | **partial** | The first capture that could be taken, ~0.5 s after launch started, already showed the finished UI; no black or partial frame was observable (see below) |
| `type` with focus, Unicode | **works** | `hola ñandú áé 🚀` appeared in the app, accents and emoji included, plus its own `last action: typing` line |
| `key` with focus, a chord | **works** | `ctrl+shift+p` toggled the app's palette overlay and set `last action: ctrl+shift+p` |
| `click` with focus, by coordinates | **works** | A click at (95, 185), read off a screenshot, ran the app's `Save` handler |
| `type --no-focus` | **works** | Text arrived while the app was covered and not foreground (`value: ñandú`) |
| `click --no-focus` | **works** | The `Save` handler ran while the app was covered and not foreground |
| `key --no-focus`, a chord | **does not work** | `ctrl+shift+p` did not trigger the app's shortcut; the letter leaked into the text instead (`value: ñandúpp`) |
| `tree` | **works** | The UI Automation tree holds the app's widgets with roles, names and client-area bounds |
| `find`, selectors | **works** | `button[name="Save"]` and `edit` each matched exactly the intended element |
| `click --selector` | **works** | Clicked the middle of the matched element; the app ran `Save` |
| `invoke` | **works** | `Save` ran through its UI Automation Invoke pattern, with no mouse and no cursor |
| Locked session, monitor off | **pending** | [Manual procedure](#pending-manual-checks); not run |

### The window, its size and its title bar

```
$ gentle-view.exe launch --json -- fixtures/gpui-fixture/target/debug/gpui-fixture.exe
  "pid": 25580,
    "id": 2688314,
    "pid": 25580,
    "process_name": "gpui-fixture.exe",
    "title": "gentle-view gpui fixture",
    "bounds": { "x": 501, "y": 230, "width": 918, "height": 622 }

$ gentle-view.exe resize 2688314 800x600
id: 2688314
bounds: x=501 y=230 width=818 height=647
client_size: 800x600

$ gentle-view.exe screenshot 2688314 -o 01-client-800x600.png --json
  "width": 800,
  "height": 600,
  "frame": false
```

Two numbers are worth keeping: the frame is 818x647 around an 800x600 client
area (9 px borders, a 39 px title bar and 8 px below it), and the PNG is exactly
the client area the app draws into.

**GPUI on Windows at this revision uses the operating system's title bar, not a
title bar of its own.** `--frame` captured it (icon, title, minimize, maximize,
close) and the default capture did not, so the earlier assumption that a GPUI
window draws its own title bar inside the client area is wrong for
`1d029c5`: a client-area screenshot of a GPUI app is the app's content and
nothing else, which is exactly what a base-vs-head comparison wants. That holds
for the window options this fixture asks for, not for GPUI in general:
`gentle-shell-gpui`, below, is an undecorated window whose client area contains
the title bar the app draws itself.

### Occlusion

The fixture was covered by a maximized Notepad (`bounds: x=-9 y=-9 width=1938
height=1038`, the whole screen) and screenshotted again. Comparing the two
captures pixel by pixel: 54 differing pixels, all of them between rows 591 and
599 at the bottom edge; the other 480 000 pixels were identical. Windows
Graphics Capture returned the app's own surface, not the window on top of it.

### Timing of the first frame

```text
launch returned after 491 ms: id=459274 bounds={'x': 501, 'y': 230, 'width': 918, 'height': 622}
ff-00 started@    493 ms  finished@    994 ms  900x575 mean= 93.29 distinct_bytes=212
ff-01 started@    994 ms  finished@   1465 ms  900x575 mean= 93.29 distinct_bytes=212
... (12 more samples, all identical)
```

The first capture that could be taken — starting 493 ms after the launch command,
which is as soon as the window existed — already held the finished UI, and every
later sample was byte-identical. In other words the app paints its first frame
faster than this API can observe: one `screenshot` call costs about 0.5 s in a
debug build (497 ms, 502 ms and 507 ms measured back to back), which is the
resolution limit of the measurement. What can be stated: no black frame, no
half-drawn frame and no stale frame was ever captured, and a caller can
screenshot as soon as `launch` returns.

### Input with focus

```text
$ gentle-view.exe type 2688314 "hola ñandú áé 🚀"
text: hola ñandú áé 🚀
delivery: focus

$ gentle-view.exe key 2688314 ctrl+shift+p
chords: ctrl+shift+p
delivery: focus

$ gentle-view.exe click 2688314 95 185
x: 95 y: 185 button: left count: 1
delivery: focus
```

Each was confirmed on a later screenshot: after `type` the app printed
`value: hola ñandú áé 🚀` and `last action: typing`; after the chord its palette
overlay appeared and it printed `last action: ctrl+shift+p`; after the click it
printed `saved: hola ñandú áé 🚀` and `last action: Save clicked`. Accents, `ñ`
and the emoji all arrived intact through `SendInput`'s Unicode path, on a
Spanish keyboard layout.

**Focus is the app's business, and a GPUI app moves it on click.** The fixture's
`Save` element is focusable, so clicking it moved GPUI's focus onto the button:
the tree then reported `Button "Save" ... focused`, and the characters of a
following `type` were dropped while `gentle-view` still reported that it sent
them. Clicking the text input's area (client `400 90`) returned focus to the root
node and typing worked again. A scenario therefore has to click the field it
wants to type into before typing; `type` cannot know that the target app dropped
its characters.

### `--no-focus` (PostMessage)

Run with the fixture covered by a maximized Notepad, so the foreground window was
Notepad and the mouse never moved.

| Command | Result |
|---|---|
| `type <id> "ñandú" --no-focus` | **works**: the tree showed `value: ñandú` and `last action: typing` |
| `key <id> p --no-focus` | the character arrives: `value: ñandúp` |
| `key <id> ctrl+shift+p --no-focus` | **does not work**: the shortcut never fired (`last action` stayed `typing`, no palette) and the letter leaked into the text (`value: ñandúpp`) |
| `click <id> 95 184 --no-focus` | **works**: `saved: ñandúpp`, `last action: Save clicked` |

Why, from GPUI's own source at that revision: a posted `WM_CHAR` is handled
directly by the window procedure, so typed text arrives; but a key press only
reaches the app's key handling through the shell it derives from its own message
loop, and GPUI reads the modifier state with `GetKeyState` / `GetKeyboardState`,
which `PostMessage` never changes. So a posted chord arrives as the bare letter.
The leaked character is worse than nothing: a scenario that used
`key --no-focus ctrl+s` would type `s` into the app.

**Verdict:** `--no-focus` is usable for `type` and mouse clicks on GPUI, and not
usable for shortcuts. A scenario that presses a chord must use the default
focus delivery.

### The accessibility tree

No environment variable or flag is needed: GPUI's Windows window code registers
an `accesskit_windows` adapter unconditionally (no accessibility gate; the only
environment variable its platform module reads is `DISABLE_DIRECT_COMPOSITION`),
and the adapter activates when the first client asks for the window
(`WM_GETOBJECT`), which is what `tree` does. Measured: the tree read with
`ZED_EXPERIMENTAL_A11Y=1` in the app's environment had the same shape as without
it.

```text
Window "gentle-view gpui fixture" class=Zed::Window enabled bounds: x=-9 y=-38 width=818 height=647
  TitleBar enabled value="gentle-view gpui fixture" bounds: x=20 y=-35 width=780 height=35
    MenuBar "Sistema" automation_id=MenuBar enabled bounds: x=0 y=-29 width=28 height=28
      MenuItem "Sistema" enabled bounds: x=0 y=-29 width=28 height=28
    Button "Minimizar" enabled bounds: x=622 y=-37 width=60 height=37
    Button "Maximizar" enabled bounds: x=682 y=-37 width=59 height=37
    Button "Cerrar" enabled bounds: x=741 y=-37 width=60 height=37
  Pane "gentle-view gpui fixture" enabled bounds: x=0 y=0 width=800 height=600
    Text "gentle-view gpui fixture" enabled bounds: x=20 y=20 width=760 height=40
      Text "gentle-view gpui fixture" enabled bounds: x=20 y=20 width=760 height=40
    Edit "Message" enabled bounds: x=20 y=75 width=760 height=74
      Text enabled bounds: x=20 y=117 width=760 height=32
        Text "value: hola ñandú áé 🚀" enabled bounds: x=20 y=117 width=760 height=32
    Button "Save" enabled focused bounds: x=20 y=164 width=150 height=41
      Text "Save" enabled bounds: x=35 y=169 width=120 height=32
    Text enabled bounds: x=20 y=221 width=760 height=32
      Text "saved: hola ñandú áé 🚀" enabled bounds: x=20 y=221 width=760 height=32
    Text enabled bounds: x=20 y=268 width=760 height=32
      Text "last action: Save clicked" enabled bounds: x=20 y=268 width=760 height=32
    Window "Command palette" enabled bounds: x=100 y=100 width=400 height=62
      Text "Command palette (ctrl+shift+p toggles)" enabled bounds: x=115 y=115 width=370 height=32
```

What that measures, and what it means for writing a selector:

- Every annotated widget is there, with the role and the name the app gave it:
  the application pane, a heading, the text input as `Edit "Message"`, the button
  as `Button "Save"`, and each label.
- The bounds are client-area physical pixels and match the screenshot: the `Save`
  rect is `x=20 y=164 width=150 height=41`, and clicking its middle at (95, 184)
  is what ran the handler.
- `focused` is reported, which is how the focus finding above was observed.
- A `Dialog` role is exposed as `Window` by AccessKit's Windows adapter, so the
  palette shows up as `Window "Command palette"`: give such an element a name in
  the selector instead of a role.
- Names nest: the heading's text appears twice (the annotated `div` and its text
  child), a label is an unnamed `Text` around a named `Text`, and the OS
  title-bar buttons are part of the tree, so `window >> button` matches the three
  window buttons too. Name every step of a selector.
- Nothing is truncated at the default limits for this app: `--json` reported
  `nodes: 19, truncated: false` for the tree above minus the palette, and the
  full tree with the palette open is 21 text lines.

Selector and action commands, verbatim:

```text
$ gentle-view.exe find 2688314 'button[name="Save"]'
Button "Save" bounds: x=20 y=164 width=150 height=41

$ gentle-view.exe find 2688314 'edit'
Edit "Message" bounds: x=20 y=75 width=760 height=74

$ gentle-view.exe click 2688314 --selector 'button[name="Save"]'
x: 95
y: 184
delivery: focus

$ gentle-view.exe invoke 2688314 'button[name="Save"]'
invoked: Button "Save"
bounds: x=20 y=164 width=150 height=41
```

`invoke` is the strongest result of this spike: GPUI registers an accessible
Click action for every `.on_click()` handler, and AccessKit's Windows adapter
exposes it as the Invoke pattern, so an element can be pressed with no mouse, no
cursor, no foreground window and no focus. On a GPUI app that is the tool's most
reliable way to act on a widget.

## Real app: gentle-shell-gpui

The second app under test is the one this feature exists for:
`gentle-shell-gpui`, an unmodified release build from 2026-11-28 on
`gpui-pre 0.3.11` with `gpui-kit 0.9.0` and `accesskit` in its `Cargo.lock`.
Nothing in it was built, patched or rebuilt for this run, which is the whole point
of S2: the shipped binary was driven from the outside.

Isolation is the caller's job, not `gentle-view`'s (S10). The app was started
with `GENTLE_SHELL_GPUI_DATA_DIR` pointing at a temporary directory and with an
empty working folder — its own documented isolated-testing method — so it opened
a window instead of handing the request to the installed copy. The installed app
was left running and untouched.

An independent verifier ran this on 2026-11-30, on the same machine as the rest
of this report. Its screenshots were kept outside the repository and their paths
were not recorded, so unlike the fixture runs they are not listed under
[evidence files](#evidence-files).

| Capability | Result on the real app |
|---|---|
| `launch --json --timeout 60` | **works**: exit 0, the app's own pid, window title `Gentle Shell` |
| `windows --pid` | **works**: exactly that one window, so the installed copy took no part |
| `resize 1280x800` | **works**: `client_size: 1280x800`, window bounds 1298x809 around it |
| `screenshot` | **works**: 1280x800 PNG of the welcome screen with `You're ready.` visible, the app's own title bar inside it, and its glass/translucent background captured correctly |
| `screenshot --frame` | **works**: 1282x801 PNG |
| `tree --depth 8` | **partial**: 17 nodes on the welcome screen and 15 on the main UI, `truncated: false`, but large parts of the UI are not in it (below) |
| `find` + `invoke` | **works for a named button**: `button[name="Continue"]` matched and invoking it replaced the welcome screen with the main UI, confirmed on a later screenshot |
| `focus` + `key ctrl+b` | **works**: the app's `ToggleSidebar` shortcut hid the sidebar, confirmed on a screenshot and in the tree |
| `type`, `scroll`, `--no-focus`, `click --selector` | **not run** on the real app (reasons below) |

The 18x9 gap between the 1298x809 window bounds and the 1280x800 client area is
an invisible OS frame, and it costs the frame capture only 2x1 px. This app runs
undecorated and draws a title bar of its own as the first row of its client area.

### What the tree exposes, and what it does not

The tree finds the window and the buttons that have a name, and stops at almost
everything else. Present:

- `Window "Gentle Shell"` with `class=Zed::Window`, a `TitleBar` and a
  `MenuBar "Sistema"`.
- `Button "Open agent"`, `Button "Check again"` and `Button "Continue"`.
- Six or seven `Button`s carrying the role and no name at all: the icon buttons.
- `Minimizar`, `Maximizar` and `Cerrar`, reported `offscreen 0x0` — the operating
  system's title-bar buttons, not the ones this app draws.

Absent:

- The window controls the app draws in its own title bar (minimize, maximize,
  close): they are painted, not exposed, and the offscreen OS ones take their
  place in the tree.
- The workspace tab, `Update` and the bell.
- The `Search files` input, and the Files and Git tabs.
- Every plain text label on the screen.

Where a named element exists its bounds agree with the screenshot: `Continue` is
at 1118,725 with size 112x40 in both the tree and the PNG. A tree bound is
therefore a usable click target, and a coordinate read off a screenshot can be
checked against the tree before it is used.

What that means for selectors: `find 'button[name="X"]'` and `invoke` work on the
buttons that have a name, and nothing else on this app is reachable by role and
name today. An icon button matches `button` but no selector that names it,
several of them match the same role-only selector, and tabs, inputs and text
cannot be selected at all. Those interactions have to go through screenshot
coordinates until the app annotates them.

### The client area and the app's own title bar

The fixture uses the operating system's title bar: an 800x600 client area inside
an 818x647 frame, with `--frame` as the only capture that shows the chrome.
`gentle-shell-gpui` is the other case: a 1280x800 client area inside 1298x809
bounds with an invisible OS frame, and a title bar the app draws itself inside
the client area — workspace tab, `+`, `Update`, bell, gear, sidebar toggle and its
own min/max/close.

Two consequences for the tool's users:

- A client-area screenshot of an undecorated app contains its title bar, so a
  base-vs-head comparison cannot assume chrome-free content. There is no OS chrome
  to recover either: `--frame` measured 1282x801, two pixels wider and one pixel
  taller than the client area, against the fixture's 818x647 frame around
  800x600.
- That drawn chrome is not in the accessibility tree, so the controls inside it
  are coordinate targets only.

### Not run on the real app

- `type`: no field that accepts text is exposed by the tree, so there was nothing
  safe to type into. `type` on a GPUI app has to be aimed at a field the app
  exposes and holds focus in, which this app does not offer today.
- `click --selector`: no named element was a safe target.
- `--no-focus` and `scroll`: not tried. Their GPUI behaviour is known from the
  fixture (`--no-focus` carries text and clicks, not chords); nothing here
  contradicts it, and nothing here confirms it on the real app either.

## Known limitations

- **`key --no-focus` cannot press a chord on GPUI.** It reports success and leaks
  the letter into the app. Use the default delivery for shortcuts.
- **`type` cannot prove the app accepted its characters.** On GPUI the text only
  reaches an element that has an entity input handler registered and holds the
  app's focus; a click elsewhere silently drops it. Scenarios have to click the
  field first and verify with a later screenshot or the tree.
- **`invoke` needs the app to have a handler.** It works where the app called
  `.on_click()`; an element without one fails with a message that says to click
  it instead.
- **A `Dialog` shows up as `Window`** in the UIA tree, and the OS title-bar
  buttons are part of the tree, so role-only selectors match more than intended.
- **One screenshot costs about 0.5 s in a debug build** (497-507 ms measured),
  which also bounds how precisely the first frame can be timed.
- **The bottom edge of a captured client area can differ by a few pixels** between
  two captures of unchanged content (54 pixels in the last 9 rows here). A
  base-vs-head comparison should tolerate it, or crop it.
- Multi-monitor and mixed-DPI behaviour was not measured: this machine has a
  single 125% monitor.
- **A real app's tree can cover only part of its UI.** `gentle-shell-gpui`
  exposes its named buttons but not its icon buttons (no name), its tabs, its
  `Search files` input or any text, so selectors reach a fraction of it and the
  rest needs screenshot coordinates.
- **A custom title bar inside the client area is not exposed.** The fixture puts
  its title bar in the OS frame; the real app draws one and its window controls
  are not accessible elements, so they are clicked by coordinate.

## Pending manual checks

Both need the person at the machine. Start the fixture first (`gentle-view launch
-- fixtures/gpui-fixture/target/debug/gpui-fixture.exe`) and keep its window id,
then save this script as `spike-locked.sh` outside the repository, run it, and
lock the session with <kbd>Win</kbd>+<kbd>L</kbd> during its 30 second wait. It
records what each capability does while the session is locked.

```bash
#!/usr/bin/env bash
# Fill in the two values before running.
WINDOW_ID=REPLACE_WITH_WINDOW_ID
GENTLE_VIEW=REPLACE_WITH/target/debug/gentle-view.exe
LOG=/tmp/gentle-view-locked-$(date +%s).log

echo "lock the session now (Win+L): the checks start in 30 s" | tee "$LOG"
sleep 30

{
  echo "== focus (expected to be refused while locked)"
  "$GENTLE_VIEW" focus "$WINDOW_ID"
  echo "exit=$?"
  echo "== type, focus delivery (expected to fail or to be dropped)"
  "$GENTLE_VIEW" type "$WINDOW_ID" "lock-test"
  echo "exit=$?"
  echo "== type --no-focus"
  "$GENTLE_VIEW" type "$WINDOW_ID" "nofocus-test" --no-focus
  echo "exit=$?"
  echo "== screenshot (does a locked session still produce a frame?)"
  "$GENTLE_VIEW" screenshot "$WINDOW_ID" -o "/tmp/locked-$(date +%s).png" --json
  echo "exit=$?"
  echo "== tree (does UI Automation still answer?)"
  "$GENTLE_VIEW" tree "$WINDOW_ID"
  echo "exit=$?"
} >> "$LOG" 2>&1

echo "done: $LOG"
```

After unlocking, read `$LOG` and the PNG it names. The same script covers the
monitor-off case: run it again and switch the monitor off during the wait. Record
for each command: exit code, whether text arrived (screenshot or `tree`), and
whether `screenshot` returned a frame or an error.

## Recommendations

1. Keep Windows Graphics Capture and the client-area crop as they are: exact
   size, content only, correct while covered and while not foreground.
2. Prefer `invoke` and `click --selector` over raw coordinates for acting on a
   GPUI widget **that has a name**: `invoke` needs neither focus nor a cursor, and
   the tree is complete on a GPUI build that annotates its widgets. How far that
   reaches is the app's choice: the fixture annotates every widget, the real app
   only some (see [Real app: gentle-shell-gpui](#real-app-gentle-shell-gpui)).
3. Document, and eventually enforce, the focus rule: a scenario should click the
   field it types into, because a GPUI app moves focus itself.
4. Treat `--no-focus` as type-and-click only. For shortcuts the default delivery
   (or `invoke`) is the supported path.
5. Before a base-vs-head diff (roadmap step 2), decide how to tolerate the few
   differing pixels along the captured bottom edge.
6. Run the pending locked-session and monitor-off checks before promising an agent
   that it can keep reviewing while the machine is locked.
7. Write a real-app scenario as a mix, and say so in its steps: selectors and
   `invoke` for named buttons, screenshot coordinates for icon buttons, tabs,
   inputs and title-bar controls, and a screenshot after each coordinate step as
   the only proof that it landed on the intended widget.
8. Ask the target apps for accessibility, starting with `gentle-shell-gpui`:
   accessible names and roles on icon buttons, tabs, inputs and text, plus stable
   automation ids, is the one change that moves most of a real app from
   coordinates to selectors.

## Evidence files

Screenshots and the measurement script were kept outside the repository, in a
temporary directory on the test machine, and are not committed. What each file
was named and showed:

| File | What it shows |
|---|---|
| `01-client-800x600.png` | The fixture at 800x600: heading, empty input, `Save`, `last action: none` |
| `02-typed.png` | `value: hola ñandú áé 🚀`, `last action: typing` |
| `03-palette.png` | The palette overlay after `ctrl+shift+p`, `last action: ctrl+shift+p` |
| `04-after-click.png` | `saved: hola ñandú áé 🚀`, `last action: Save clicked` |
| `05-click-selector.png`, `06-invoke.png` | `click --selector` and `invoke` runs |
| `07-start.png`, `08-typed.png`, `09-invoke.png`, `10-click-selector.png` | A clean run: type, `invoke`, then `click --selector` |
| `11-before-occlusion.png`, `13-occluded.png` | The pair compared for the occlusion check |
| `12-frame.png` | `--frame`: the OS title bar around the same content |
| `14-nofocus-key.png`, `15-nofocus-click.png` | `--no-focus` chord (letter leaked) and `--no-focus` click (worked) |
| `first-frame/ff-00.png` ... `ff-13.png` | The first-frame timing samples |
| `pngstats.py`, `first_frame.py` | The two throwaway scripts that measured pixels and timing |
