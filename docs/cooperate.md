# One verified button press (Windows CLI)

```text
gentle-view cooperate <ID> <SELECTOR> --expect <SELECTOR> [--shared] [--json]
```

For `test_window --controls`, substitute the window id from `gentle-view windows`:

```bash
gentle-view cooperate 1234 'button[name="Save"]' --expect 'button[name="Saved"]' --json
```

The default posts a left click directly to the native button's child window.
It doesn't request foreground focus, move the real pointer or fall back to
system input. Apps can ignore the messages or react by changing focus themselves.
Both modes require exactly one enabled, visible Win32 Button with a positive
numeric automation id, matching native bounds inside the restored window and
on its UI thread. Virtual widgets without their own button HWND are unsupported.

Both modes print the window ID and client bounds to stderr, even with `--json`,
then show a click-through cyan marker for one second. The target window must
not be topmost. Keep the button center uncovered and on screen, even in the
background. The marker does not raise the window or move the pointer. Visibility
is sampled; a covered or moved center can interrupt the preview.

`--shared` grants **one real mouse click**, moving the pointer and leaving it
at the button. Use a controller that leaves the target already in the foreground.
The center must be uncovered, without mouse capture, and keyboard focus must
remain in the target. Across a one-second preview the command compares focus,
button identity and position, and Windows' last-input timestamp. It installs no
hooks and logs no typed content. Synthetic input may also pause it; timestamps
can miss events, and Windows can't make the last check atomic with delivery.

Both modes require the expected selector to be absent before and after preview.
On `paused before dispatch`, no click was sent. Inspect the current window and
selectors, then explicitly rerun to start all checks again. Nothing auto-resumes.

Success (`{"window_id":1234,"verified":true}` with `--json`) requires observing
the expected selector in a fresh tree after dispatch. The command checks about
every 50 ms for two seconds, not counting delays from a blocked provider. It
rejects truncated trees (default depth 8, 2000 nodes). This verifies a UI
transition, not its cause or a durable save; choose a specific expectation.
A provider can omit elements. Errors go to stderr with nonzero exit status.
After dispatch, an unverified result is **uncertain**: inspect the application,
never automatically retry. The command never sends the click twice.
