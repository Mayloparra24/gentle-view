# Compare two screenshots

Capture the same view at the same client size on both revisions. Copy the
screenshots to any machine with `gentle-view`; comparison needs no desktop.

```sh
gentle-view diff base.png head.png --output diff.png --tolerance 5 --json
```

`--output` must name a **new** file in an existing directory. Both inputs must
be static, 8-bit RGBA PNGs like those written by `gentle-view screenshot`, at
most 128 MiB each when decoded. The command never resizes images. A mismatch
reports both sizes, for example `incompatible PNG dimensions: base 2x2, head 1x3`.

The output is a transparent mask with changed pixels marked in opaque magenta.
Overlay it on either screenshot to see where they differ. A pixel counts once
if **any** red, green, blue or alpha value differs by more than `--tolerance`
(an integer from 0 to 255, default 0). At 5, a difference of 5 is ignored and
6 counts. At 255, even the largest possible difference is ignored.

A successful comparison exits **0**, even with differences. Without `--json`,
the command prints the mask path, count and percentage. With `--json`, CI can
apply its own policy to `changed_pixels` or `changed_percent` (0 to 100).
For example, one changed pixel in a 2×2 image gives:

```json
{
  "base": "base.png",
  "head": "head.png",
  "diff": "diff.png",
  "width": 2,
  "height": 2,
  "tolerance": 5,
  "changed_pixels": 1,
  "total_pixels": 4,
  "changed_percent": 25.0
}
```

Errors go to stderr and exit nonzero. Invalid arguments or images create no
mask. An existing output, including either input, is never overwritten.
