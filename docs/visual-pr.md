# Compare the same saved screen on two PR revisions

## Capture locally

Use a trusted, interactive Windows desktop with the same scaling, theme and
fonts for both runs. Only build and run reviewed code. In separate clean
checkouts of the PR base and head, build each fixture with
`cargo build --bins --examples`. Record the two full commit IDs (`git rev-parse HEAD`)
as `$baseSha` and `$headSha`, not the synthetic merge commit. Set `$baseFixture`
and `$headFixture` to the respective absolute paths to
`target/debug/examples/test_window.exe`.

From a trusted tool checkout, use **one** build of `gentle-view` and the same
[scenario](../examples/visual-scenario.json) for both fresh windows. Start with
a new directory outside the checkout. In PowerShell 7:

```powershell
$gv = (Resolve-Path ./target/debug/gentle-view.exe).Path
$dir = (New-Item -ItemType Directory -Path ../visual-evidence -ErrorAction Stop).FullName
foreach ($side in 'base', 'head') {
    $fixture = if ($side -eq 'base') { $baseFixture } else { $headFixture }
    $capture = (New-Item -ItemType Directory -Path "$dir/$side" -ErrorAction Stop).FullName
    $launch = & $gv launch --json -- $fixture --controls Visual | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0) { throw "Launch failed: $side" }
    & $gv scenario $launch.window.id examples/visual-scenario.json --capture-dir $capture --size 640x480 --json
    if ($LASTEXITCODE -ne 0) { throw "Capture failed: $side" }
}
```

Close the fixtures after capture. Keep `base/saved.png` and `head/saved.png`
together with their revision IDs. The script checks dimensions, not provenance:
repeat capture if either PR revision changes.

## Compare and read the report

```powershell
./examples/visual-pr.ps1 -Binary $gv -ArtifactDir $dir -BaseSha $baseSha -HeadSha $headSha
```

The script runs `gentle-view diff <BASE> <HEAD> --output <PNG> --tolerance 0 --json`.
At zero tolerance even a small difference counts. Changed pixels are evidence
for review, not a failing check. A comparison error stops publication. Use a
fresh directory for each comparison; existing outputs are not overwritten.
Open `report.md` to follow the image links, or read `result.json` for the
revision IDs, relative paths, dimensions, tolerance, counts and percentage.

## GitHub Actions: consume and publish

These are example **steps**, not an installed workflow. Use a trusted PR job
on `windows-latest` with `permissions: contents: read`. A trusted preceding
stage must already have supplied the same tool build at `tools/gentle-view.exe`,
the reviewed script at `examples/visual-pr.ps1`, and a same-run artifact named
`captures-<base SHA>-<head SHA>` containing just the two PNGs under `base/` and
`head/`. Upload from the capture root to preserve both subdirectories. Verify
the capture source and IDs before accepting them. No hosted desktop is needed.
Do not check out or execute PR code, persist credentials, or use secrets.

```yaml
- uses: actions/download-artifact@v4
  with:
    name: captures-${{ github.event.pull_request.base.sha }}-${{ github.event.pull_request.head.sha }}
    path: evidence
- name: Compare saved screens
  shell: pwsh
  env:
    BASE_SHA: ${{ github.event.pull_request.base.sha }}
    HEAD_SHA: ${{ github.event.pull_request.head.sha }}
  run: |
    ./examples/visual-pr.ps1 -Binary ./tools/gentle-view.exe -ArtifactDir ./evidence `
      -BaseSha $env:BASE_SHA -HeadSha $env:HEAD_SHA >> $env:GITHUB_STEP_SUMMARY
- uses: actions/upload-artifact@v4
  id: bundle
  with:
    name: visual-${{ github.event.pull_request.head.sha }}
    path: evidence/
    if-no-files-found: error
- name: Link the review bundle
  shell: pwsh
  env:
    BUNDLE_URL: ${{ steps.bundle.outputs.artifact-url }}
  run: |
    "[Download base, head, diff, Markdown and JSON]($env:BUNDLE_URL)" >> $env:GITHUB_STEP_SUMMARY
```

Open the run summary from the PR checks. Download and extract the entire
artifact before opening `report.md`; GitHub's summary cannot resolve paths
inside a ZIP.
