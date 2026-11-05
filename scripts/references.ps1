# Clone or update the reference library listed in references/manifest.json.
# Shallow, single-branch clones into references/<id>/ (git-ignored); writes references/lock.json
# with the commit of each clone. Nothing in a clone is built or executed.
# Usage: powershell -ExecutionPolicy Bypass -File scripts/references.ps1 [-Update] [-Only id,id] [-Root E:\pw-references]
# The clones may live elsewhere (another drive): pass -Root or set PW_REFERENCES_DIR. The manifest
# and lock stay in references/.
param([switch]$Update, [string[]]$Only, [string]$Root = $env:PW_REFERENCES_DIR)
$ErrorActionPreference = 'Continue'
# The list is the app's, beside its Work Space definition (ADR 0027).
$repo = Split-Path -Parent $PSScriptRoot
$definition = if ($env:PW_WORKSPACE) { $env:PW_WORKSPACE } else { [IO.Path]::GetFullPath((Join-Path $repo '../../PatchWork-Test/New/data/workspaces/PatchWork/patchwork.workspace.json')) }
$library = @((Get-Content -Raw $definition | ConvertFrom-Json).groups | Where-Object { $_.referenceManifest })[0].referenceManifest
$refs = Join-Path (Split-Path -Parent $definition) (Split-Path -Parent $library.path)
$manifest = Get-Content (Join-Path $refs 'manifest.json') -Raw | ConvertFrom-Json
$clones = if ($Root) { $Root } else { $library.clones }
New-Item -ItemType Directory -Force $clones | Out-Null
$lock = [ordered]@{}
# Accept `-Only a,b` from PowerShell and `-Only "a,b"` from other shells.
if ($Only) { $Only = @($Only | ForEach-Object { $_ -split ',' } | ForEach-Object { $_.Trim() } | Where-Object { $_ }) }
$known = @($manifest.repos | ForEach-Object { $_.id })
foreach ($r in $manifest.repos) {
    if (-not $r.url) { continue }
    if ($Only -and -not ($Only -contains $r.id)) { continue }
    $dir = Join-Path $clones $r.id
    if (-not (Test-Path (Join-Path $dir '.git'))) {
        Write-Host "clone  $($r.id)" -ForegroundColor Cyan
        git clone --quiet --depth 1 --single-branch $r.url $dir
    } elseif ($Update) {
        Write-Host "update $($r.id)" -ForegroundColor Cyan
        git -C $dir fetch --quiet --depth 1 origin
        git -C $dir reset --quiet --hard FETCH_HEAD
    }
    if (Test-Path (Join-Path $dir '.git')) {
        $lock[$r.id] = [ordered]@{ url = $r.url; commit = (git -C $dir rev-parse HEAD); date = (git -C $dir log -1 --format=%cs); path = $dir }
    } else {
        Write-Host "FAILED $($r.id)" -ForegroundColor Red
        $lock[$r.id] = [ordered]@{ url = $r.url; commit = $null; error = 'clone failed' }
    }
}
$lockPath = Join-Path $refs 'lock.json'
if ($Only -and (Test-Path $lockPath)) {
    $old = Get-Content $lockPath -Raw | ConvertFrom-Json
    foreach ($p in $old.PSObject.Properties) { if (-not $lock.Contains($p.Name) -and ($known -contains $p.Name)) { $lock[$p.Name] = $p.Value } }
}
($lock | ConvertTo-Json -Depth 4) | Out-File -Encoding utf8 $lockPath
Write-Host "lock: $lockPath ($($lock.Count) repos)"
