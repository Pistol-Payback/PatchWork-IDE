# The default plugins' gate. Each plugin is a repository of its own beside this one (ADR 0027): its
# check.ps1 runs this with -Plugin <id>; with no -Plugin this gates every root of the Work Space's
# Plugins group, then runs the built libraries together. Native code is allowed in a store only
# this gate uses, never the user's own decisions.
# Usage: pwsh scripts/plugins-gate.ps1 [-Plugin <id>]
param([string]$Plugin = '')
$ErrorActionPreference = 'Stop'
$patchwork = Split-Path -Parent $PSScriptRoot
Set-Location $patchwork
# The Work Space definition is the app's, in its data folder (ADR 0027); this is where the test copy keeps it.
if (-not $env:PW_WORKSPACE) { $env:PW_WORKSPACE = [IO.Path]::GetFullPath((Join-Path $patchwork '../../PatchWork-Test/New/data/workspaces/PatchWork/patchwork.workspace.json')) }
$workspace = Get-Content -Raw $env:PW_WORKSPACE | ConvertFrom-Json

$target = if (-not $env:CARGO_TARGET_DIR) { Join-Path $patchwork 'target' } elseif ([IO.Path]::IsPathRooted($env:CARGO_TARGET_DIR)) { $env:CARGO_TARGET_DIR } else { [IO.Path]::GetFullPath((Join-Path $patchwork $env:CARGO_TARGET_DIR)) }
$env:CARGO_TARGET_DIR = $target
$env:PW_PLUGINS_TARGET = $target
$env:PW_DATA_DIR = Join-Path $target 'plugin-gate-data'
if (Test-Path $env:PW_DATA_DIR) { Remove-Item -Recurse -Force $env:PW_DATA_DIR }

function Step([string]$name, [scriptblock]$body) {
    Write-Host "==> $name" -ForegroundColor Cyan
    $global:LASTEXITCODE = 0
    & $body
    if ($LASTEXITCODE -ne 0) { Write-Host "FAILED: $name" -ForegroundColor Red; exit $LASTEXITCODE }
}

$cli = { param([string[]]$a) cargo run -q --locked -p patchwork-cli -- @a }
$roots = @($workspace.groups | Where-Object { $_.name -eq 'Plugins' } | ForEach-Object { $_.roots })
$selected = if ($Plugin) { @($roots | Where-Object { $_.id -eq $Plugin }) } else { $roots }
if ($selected.Count -eq 0) { Write-Host "no root `"$Plugin`" in the Plugins group"; exit 1 }

foreach ($r in $selected) {
    $dir = $r.path
    if (-not (Test-Path (Join-Path $dir 'plugin.json'))) { Write-Host "the plugin root isn't here: $dir"; exit 1 }
    $manifest = Join-Path $dir 'Cargo.toml'
    if (Test-Path $manifest) {
        Step "$($r.id): cargo fmt" { cargo fmt --all --manifest-path $manifest -- --check }
        Step "$($r.id): cargo clippy" { cargo clippy --all-targets --all-features --locked --manifest-path $manifest -- -D warnings }
        Step "$($r.id): cargo test" { cargo test --locked --manifest-path $manifest }
    }
    $law = Join-Path $dir 'law'
    if (Test-Path (Join-Path $law 'lakefile.toml')) {
        Step "$($r.id): Law (Lean)" { Push-Location $law; try { lake build } finally { Pop-Location } }
    }
    foreach ($s in $r.build.steps) {
        Step "$($r.id): build (release, into bin/)" {
            Push-Location $dir
            $run = $s.windows
            & $run[0] $run[1..($run.Count - 1)]
            Pop-Location
        }
        Step "$($r.id): allow this build (gate store)" { & $cli @('plugins', 'allow', $r.id) | Out-Null }
    }
}

# Loads with no report but about native code that isn't built or allowed here; what was built loads.
Step 'patchwork: the plugins load' {
    $out = (& $cli @('plugins')) -join "`n" | ConvertFrom-Json
    $native = 'renderer.plugin-known', 'plugin.native-missing', 'plugin.native-unconfirmed'
    $other = @($out.data.violations | Where-Object { $native -notcontains $_.rule })
    $other | ForEach-Object { Write-Host "$($_.rule): $($_.message)" }
    $bad = @($selected | Where-Object { $id = $_.id; -not ($out.data.plugins | Where-Object { $_.id -eq $id }) })
    $bad | ForEach-Object { Write-Host "not loaded: $($_.id)" }
    $unloaded = @($selected | Where-Object { $_.build.steps } | ForEach-Object {
            $id = $_.id
            $out.data.plugins | Where-Object { $_.id -eq $id -and $_.native -and $_.native.state -ne 'loaded' }
        })
    $unloaded | ForEach-Object { Write-Host "$($_.id): native $($_.native.state)" }
    $global:LASTEXITCODE = if ($other.Count + $bad.Count + $unloaded.Count -gt 0) { 1 } else { 0 }
}
# The plugins' architecture is part of the one Work Space ACF (ADR 0018 amendment 2): their Systems
# claim their files with root-qualified selectors.
Step 'patchwork: the Work Space architecture' { & $cli @('check', 'architecture/workspace.acf') | Out-Null }
if ($Plugin) { Write-Host 'All checks passed.' -ForegroundColor Green; exit 0 }

Step 'patchwork: a branch plan through the Rust pack' { & $cli @('call', 'island:branch_plan', '--arg', 'systems=sys.core') | Out-Null }
Step 'patchwork: architecture scene through the libraries' { & $cli @('scene', 'architecture/workspace.acf', '--focus', 'sys.patchwork') | Out-Null }
# The Work Space writes its view as a plain ACF (core.* blocks); the ACF tools read only ACF files.
Step 'patchwork: the Work Space view' { & $cli @('workspace', '--view') | Out-Null }
$view = Join-Path (Split-Path -Parent $env:PW_WORKSPACE) '.patchwork/workspace.view.acf'
Step 'patchwork: Work Space scene through the libraries' { & $cli @('scene', $view) | Out-Null }
Step 'patchwork: example scene through the libraries' { & $cli @('scene', 'examples/aws-shop.acf', '--focus', 'sys.shop', '--plugins', 'examples/plugins') | Out-Null }
Step 'patchwork: an architecture function' { & $cli @('call', 'patchwork-architecture:systems', '--arg', 'file=architecture/workspace.acf') | Out-Null }
# The acf plugin's registered functions, as an agent reaches them (read-only on PatchWork's files).
Step 'patchwork: acf functions' {
    & $cli @('call', 'acf:info', '--arg', 'file=architecture/workspace.acf') | Out-Null
    if ($LASTEXITCODE -eq 0) { & $cli @('call', 'acf:get', '--arg', 'file=architecture/workspace.acf', '--arg', 'key=sys.workspace') | Out-Null }
    if ($LASTEXITCODE -eq 0) { & $cli @('call', 'acf:walk', '--arg', "file=$view", '--arg', 'depth=2') | Out-Null }
}

Write-Host 'All checks passed.' -ForegroundColor Green
