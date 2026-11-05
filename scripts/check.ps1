# PatchWork gate: fmt, clippy, tests, architecture check, Lean proofs, Bend kernels.
# Usage: pwsh scripts/check.ps1   (or: powershell -ExecutionPolicy Bypass -File scripts/check.ps1)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
# The Work Space definition is the app's, in its data folder (ADR 0027); this is where the test copy keeps it.
if (-not $env:PW_WORKSPACE) { $env:PW_WORKSPACE = [IO.Path]::GetFullPath((Join-Path $root '../../PatchWork-Test/New/data/workspaces/PatchWork/patchwork.workspace.json')) }
$workspace = Get-Content -Raw $env:PW_WORKSPACE | ConvertFrom-Json

$lake = Join-Path $env:USERPROFILE '.elan\bin\lake.exe'
if (-not (Test-Path $lake)) { $lake = 'lake' }

function Step([string]$name, [scriptblock]$body) {
    Write-Host "==> $name" -ForegroundColor Cyan
    & $body
    if ($LASTEXITCODE -ne 0) { Write-Host "FAILED: $name" -ForegroundColor Red; exit $LASTEXITCODE }
}

Step 'cargo fmt' { cargo fmt --all -- --check }
Step 'cargo clippy' { cargo clippy --all-targets --locked -- -D warnings }
Step 'cargo test' { cargo test --locked }
# The default plugins are plugins like any other (ADR 0017): each is a repository of its own beside
# this one (ADR 0027), with its own gate (scripts/plugins-gate.ps1 runs them all). Native code runs
# here only once allowed, in the gate's own store (target/.../gate-data): the one plugin program
# that runs in this gate is the Rust pack, built from its root by the Work Space's recipe. A root
# the gate can't reach fails it (ADR 0025), and the user's own decisions are never read.
$target = if (-not $env:CARGO_TARGET_DIR) { Join-Path $root 'target' } elseif ([IO.Path]::IsPathRooted($env:CARGO_TARGET_DIR)) { $env:CARGO_TARGET_DIR } else { [IO.Path]::GetFullPath((Join-Path $root $env:CARGO_TARGET_DIR)) }
$env:PW_DATA_DIR = Join-Path $target 'gate-data'
if (Test-Path $env:PW_DATA_DIR) { Remove-Item -Recurse -Force $env:PW_DATA_DIR }
Step 'build the Rust pack from its root' {
    $pack = $workspace.groups.roots | Where-Object { $_.id -eq 'patchwork-rust' }
    $dir = $pack.path
    if (-not (Test-Path (Join-Path $dir 'plugin.json'))) { Write-Host "the patchwork-rust root isn't here: $dir"; $global:LASTEXITCODE = 1; return }
    $env:PW_PLUGINS_TARGET = $target
    Push-Location $dir
    foreach ($s in $pack.build.steps) {
        $run = $s.windows
        & $run[0] $run[1..($run.Count - 1)]
        if ($LASTEXITCODE -ne 0) { break }
    }
    Pop-Location
    if ($LASTEXITCODE -ne 0) { return }
    cargo run -q --locked -p patchwork-cli -- plugins allow patchwork-rust | Out-Null
}
Step 'patchwork check' { cargo run -q --locked -p patchwork-cli -- check --require-pack }
# Every ACF round-trips through the binary encoding exactly (ADR 0019, until the cutover).
Step 'binary ACF round trip' { cargo run -q --locked -p patchwork-cli -- acf convert --check architecture/workspace.acf examples/aws-shop.acf --plugins examples/plugins | Out-Null }
# Every plugin loads; the only reports allowed are about native code, which never runs here.
Step 'patchwork plugins' {
    $out = (cargo run -q --locked -p patchwork-cli -- plugins --plugins examples/plugins) -join "`n" | ConvertFrom-Json
    $native = 'renderer.plugin-known', 'plugin.native-missing', 'plugin.native-unconfirmed'
    $other = @($out.data.violations | Where-Object { $native -notcontains $_.rule })
    if ($other.Count -gt 0) { $other | ForEach-Object { Write-Host "$($_.rule): $($_.message)" }; $global:LASTEXITCODE = 1 } else { $global:LASTEXITCODE = 0 }
}
Step 'example documents' { cargo run -q --locked -p patchwork-cli -- validate examples/aws-shop.acf --plugins examples/plugins }
Step 'isolation plan' { cargo run -q --locked -p patchwork-cli -- session plan --select sys.workspace,sys.index | Out-Null }
Step 'work space' { cargo run -q --locked -p patchwork-cli -- workspace | Out-Null }
Step 'render profiles' { cargo run -q --locked -p patchwork-cli -- render-profiles examples/aws-shop.acf --plugins examples/plugins }
# The fact catalogue (ADR 0021): a release build reopens the Work Space's facts within the budget
# (rule 1: performance is a feature), from the same generation (nothing re-cut). Best of three.
Step 'fact catalogue: warm open within budget (release)' {
    cargo build -q --release --locked -p patchwork-cli
    if ($LASTEXITCODE -ne 0) { return }
    $exe = Join-Path $target 'release/patchwork.exe'
    # Each answer must be a successful envelope from a published generation (a failed call has
    # no generation, and two of them would compare equal).
    $ok = { param($e) $e.status -eq 'ok' -and $null -ne $e.data.result.generation -and [long]$e.data.result.generation -gt 0 }
    $first = (& $exe call patchwork:facts) -join "`n" | ConvertFrom-Json
    $budget = 1500; $best = [long]::MaxValue; $same = (& $ok $first)
    for ($i = 0; $i -lt 3; $i++) {
        $sw = [Diagnostics.Stopwatch]::StartNew()
        $again = (& $exe call patchwork:facts) -join "`n" | ConvertFrom-Json
        $sw.Stop()
        $best = [Math]::Min($best, $sw.ElapsedMilliseconds)
        if (-not (& $ok $again) -or $again.data.result.generation -ne $first.data.result.generation) { $same = $false }
    }
    $first = $first.data.result
    Write-Host "warm open: $best ms (budget $budget ms), generation $($first.generation)"
    $global:LASTEXITCODE = if ($same -and $best -le $budget) { 0 } else { 1 }
}
Step 'shared editor snapshot' { node vendor/shared-text-editor/scripts/verify-snapshot.mjs }
Step 'reference index' { python -I scripts/check_reference_index.py }
Step 'lean (lake build)' { Push-Location proofs; & $lake build; $code = $LASTEXITCODE; Pop-Location; $global:LASTEXITCODE = $code }
Step 'bend kernels' { foreach ($kernel in Get-ChildItem analysis/bend -Filter *.bend) { bend run-rs $kernel.FullName; if ($LASTEXITCODE -ne 0) { break } } }

Write-Host 'All checks passed.' -ForegroundColor Green
