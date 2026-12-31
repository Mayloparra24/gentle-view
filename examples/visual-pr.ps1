#requires -Version 7.0
param(
    [Parameter(Mandatory)][string]$Binary,
    [Parameter(Mandatory)][string]$ArtifactDir,
    [Parameter(Mandatory)][ValidatePattern('\A[0-9a-fA-F]{40}\z')][string]$BaseSha,
    [Parameter(Mandatory)][ValidatePattern('\A[0-9a-fA-F]{40}\z')][string]$HeadSha
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$exe = (Get-Item -LiteralPath $Binary).FullName
$root = (Get-Item -LiteralPath $ArtifactDir).FullName
$base = 'base/saved.png'
$head = 'head/saved.png'
$diff = 'diff.png'
foreach ($capture in $base, $head) {
    if (!(Test-Path -LiteralPath (Join-Path $root $capture) -PathType Leaf)) {
        throw "Missing capture: $capture"
    }
}
foreach ($output in $diff, 'result.json', 'report.md') {
    if (Test-Path -LiteralPath (Join-Path $root $output)) {
        throw "Use a fresh artifact directory: $output already exists"
    }
}

$png = Join-Path $root $diff
$json = & $exe diff (Join-Path $root $base) (Join-Path $root $head) --output $png --tolerance 0 --json
if ($LASTEXITCODE -ne 0) { throw "gentle-view diff failed (exit $LASTEXITCODE)" }
$result = $json | ConvertFrom-Json
if ($result.width -ne 640 -or $result.height -ne 480 -or $result.tolerance -ne 0) {
    throw 'Expected a 640x480 comparison at tolerance 0'
}
if (!(Test-Path -LiteralPath $png -PathType Leaf)) { throw 'Missing diff.png' }

# Keep the CLI metrics, but make all paths relative to the extracted bundle.
$result.base = $base
$result.head = $head
$result.diff = $diff
$result | Add-Member -NotePropertyMembers @{base_sha = $BaseSha; head_sha = $HeadSha}
$summary = @"
## Visual comparison: saved

- Base: $BaseSha
- Head: $HeadSha

$($result.changed_pixels) of $($result.total_pixels) pixels changed ($($result.changed_percent)%) at $($result.width)x$($result.height), tolerance $($result.tolerance).
"@
$result | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $root 'result.json')
@"
$summary

[Base]($base) | [Head]($head) | [Highlighted diff]($diff) | [JSON](result.json)
"@ | Set-Content -LiteralPath (Join-Path $root 'report.md')
$summary
