# Changelog

## v0.2.0 (Unreleased)

Compare the same screen on two revisions of a Windows app. Replay one scenario,
capture a named PNG on each revision, then review the changed pixels without
needing a desktop for the comparison.

### Breaking change: background shortcuts

Since v0.1.0, `key --no-focus` and MCP `press_keys` with `no_focus: true` have
been narrowed to **one Ctrl+A on the native Windows Edit control's own HWND**.
The top-level window ID is not a substitute. Other shortcuts, sequences,
GPUI targets and RichEdit controls are rejected without foreground fallback.
For other shortcuts, omit `--no-focus` or set `no_focus: false` on a desktop
where the tool can take focus. Background typing and pointer input remain
experimental.

`delivery: edit-select-all` confirms the selection, not execution of an app
shortcut. Empty fields and text longer than 65,535 UTF-16 units cannot be
verified. Inspect the selection after a timeout or failed verification; it
may already have changed.

### Improvements

- **Replay a scenario.** The CLI validates JSON steps before acting on one
  window. Wait for an element, assert its presence or absence, invoke it and
  capture named screenshots at a verified client size. A failed step stops
  the run without undoing earlier actions.
- **Compare PNGs.** `diff` writes a transparent mask with changed pixels in
  magenta. Equal-size RGBA8 images are compared channel by channel. A change
  must exceed `--tolerance` (0–255, default 0). Differences exit 0; use
  `changed_pixels` or `changed_percent` from `--json` for CI policy.
- **Share PR evidence.** The PowerShell 7 example in `examples/visual-pr.ps1`
  compares two 640×480 captures at tolerance 0. It records both supplied commit
  IDs and metrics in `result.json` and `report.md`. The report links to the
  base, head, `diff.png` and JSON in the extracted bundle. `docs/visual-pr.md`
  includes sample Actions steps, not a preconfigured workflow.
- **Verify one native button press.** `cooperate` previews the target and
  checks for a new UI Automation match after dispatch. It posts directly to
  the button by default. Only `--shared` permits a real click on an already
  foreground target. Inspect an unverified result before acting again.
- **Understand backend limits.** `doctor` now explains what it checks and
  suggests a next step per capability in text and JSON. It does not test the
  live session or target window.

`scenario`, `diff` and `cooperate` are CLI-only, not MCP tools.

### Fixes

- Recheck foreground and keyboard focus before global input. Key sequences
  stop on focus loss instead of taking focus back. Checks and delivery are
  not atomic; leave the desktop alone during input.
- Reject wheel distances outside −273 to 273 notches on either axis before
  sending input, including in background mode.
- Validate drag paths before starting and distinguish interrupted input from
  a rejected action. An interrupted drag attempts to release the button.
- Invoke the selected UI Automation object directly instead of retracing a
  tree path that may now point to another control.
- Pause cooperative clicks on detected target takeover, a covered button
  center (including disabled controls) or a gap between monitors. Partial
  shared input is reported as uncertain, not retried as a second click.
