# PatchWork building itself: configure an installed build of PatchWork (New, or Base after a
# promote) as a test copy. The `patchwork` repository's `install` step runs this after Rebuild
# installs New (patchwork.workspace.json); promote.ps1 runs it on Base. It works through the
# copy's own CLI, so only the copy's data folder changes, never the user's.
#
#   dev-copy.ps1 -Copy <installed folder> [-Workspace <patchwork.workspace.json>]
param(
    [Parameter(Mandatory = $true)][string]$Copy,
    [string]$Workspace = ''
)
$ErrorActionPreference = 'Stop'
$cli = Join-Path $Copy 'patchwork.exe'
if (-not (Test-Path $cli)) { throw "$cli is missing: this is not an installed PatchWork build" }
$plugins = Join-Path $Copy 'plugins'

# Its own plugins, never the repositories' freshly built ones; the Work Space it opens is kept
# once set (it is the user's choice), named here only for a new copy, or when the copy still
# names the retired patchwork.workspace.acf (ADR 0018 amendment 1).
$prefs = (& $cli call patchwork:preferences | ConvertFrom-Json).data.result
$set = @('--arg', "pluginDirs=$plugins")
$retired = $prefs.workspace -and ((Split-Path -Leaf $prefs.workspace) -eq 'patchwork.workspace.acf')
if ($Workspace -and (-not $prefs.workspace -or $retired)) { $set += @('--arg', "workspace=$Workspace") }
& $cli call patchwork:preferences @set | Out-Null
if ($LASTEXITCODE -ne 0) { throw "setting the copy's preferences failed ($LASTEXITCODE)" }

# The Rebuild click is the consent for the plugin code this build produced, by its exact
# bytes, in this copy's own store only.
foreach ($manifest in Get-ChildItem -Path $plugins -Filter plugin.json -Recurse -Depth 1) {
    $m = Get-Content -Raw $manifest.FullName | ConvertFrom-Json
    if (-not ($m.components | Where-Object { $_.kind -eq 'native' -or $_.kind -eq 'languagePack' })) { continue }
    & $cli plugins allow $m.id | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "allowing $($m.id) in the copy failed ($LASTEXITCODE)" }
    Write-Output "allowed $($m.id) in $Copy"
}
Write-Output "configured $Copy"
