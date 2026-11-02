# PatchWork building itself: make the installed build (New) the trusted Base, the copy to run the
# IDE from while New is rebuilt (so a broken New can always be rebuilt). Development tooling,
# not a PatchWork feature.
#
#   promote.ps1 [-Root <output root>]   (default: ../PatchWork-Test, the Work Space's `tests`)
param([string]$Root = (Join-Path $PSScriptRoot '..\..\PatchWork-Test'))
$ErrorActionPreference = 'Stop'
$Root = (Resolve-Path $Root).Path
$new = Join-Path $Root 'New'
$base = Join-Path $Root 'Base'
if (-not (Test-Path (Join-Path $Root '.patchwork-test'))) { throw "$Root is not a PatchWork output root" }
if (-not (Test-Path (Join-Path $new 'build.json'))) { throw "$new holds no installed build" }

# Never replace a Base that is running (Windows locks a running image): check before deleting.
if (Test-Path $base) {
    foreach ($f in Get-ChildItem -Path $base -File -Recurse) {
        try { [IO.File]::Open($f.FullName, 'Open', 'Write', 'ReadWrite').Close() }
        catch { throw "$base is running ($($f.FullName) is in use): close it, then promote again; nothing was deleted" }
    }
    Remove-Item -Recurse -Force $base
}
Copy-Item -Recurse $new $base
& (Join-Path $PSScriptRoot 'dev-copy.ps1') -Copy $base
$v = (Get-Content -Raw (Join-Path $base 'build.json') | ConvertFrom-Json).version
Write-Output "promoted build $v to $base"
