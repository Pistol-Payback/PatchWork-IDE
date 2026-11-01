# PatchWork gate: fmt, clippy, tests, architecture check, Lean proofs, Bend kernels.
# Usage: pwsh scripts/check.ps1   (or: powershell -ExecutionPolicy Bypass -File scripts/check.ps1)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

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
# The default plugins live in ../PatchWork-Plugins (ADR 0016/0017): build their native libraries
# from source and test them; then allow exactly those builds in a store the gate alone uses
# (target/.../gate-data) — the user's own decisions are never read or written here.
$plugins = Join-Path (Split-Path -Parent $root) 'PatchWork-Plugins'
$target = if ($env:CARGO_TARGET_DIR) { [IO.Path]::GetFullPath((Join-Path $root $env:CARGO_TARGET_DIR)) } else { Join-Path $root 'target' }
# Its own build folder: it has its own lockfile, so sharing PatchWork's would mix artifacts.
$env:PW_PLUGINS_TARGET = Join-Path $target 'plugins'
Step 'plugins: build' { & (Join-Path $plugins 'build.ps1') }
Step 'plugins: test' {
    $saved = $env:CARGO_TARGET_DIR; $env:CARGO_TARGET_DIR = $env:PW_PLUGINS_TARGET
    cargo test --locked --manifest-path (Join-Path $plugins 'Cargo.toml'); $code = $LASTEXITCODE
    $env:CARGO_TARGET_DIR = $saved; $global:LASTEXITCODE = $code
}
$env:PW_DATA_DIR = Join-Path $target 'gate-data'
if (Test-Path $env:PW_DATA_DIR) { Remove-Item -Recurse -Force $env:PW_DATA_DIR }
Step 'plugins: allow these builds (gate store)' {
    cargo run -q --locked -p patchwork-cli -- plugins allow core | Out-Null
    if ($LASTEXITCODE -eq 0) { cargo run -q --locked -p patchwork-cli -- plugins allow patchwork-architecture | Out-Null }
}
Step 'patchwork check' { cargo run -q --locked -p patchwork-cli -- check }
Step 'patchwork plugins' { cargo run -q --locked -p patchwork-cli -- plugins --plugins examples/plugins | Out-Null }
Step 'example documents' { cargo run -q --locked -p patchwork-cli -- validate examples/aws-shop.acf --plugins examples/plugins }
Step 'architecture scene' { cargo run -q --locked -p patchwork-cli -- scene architecture/patchwork.acf --focus sys.patchwork | Out-Null }
Step 'render scene' { cargo run -q --locked -p patchwork-cli -- scene examples/aws-shop.acf --focus sys.shop --plugins examples/plugins | Out-Null }
Step 'isolation plan' { cargo run -q --locked -p patchwork-cli -- session plan --select sys.workspace,sys.index | Out-Null }
Step 'work space' { cargo run -q --locked -p patchwork-cli -- workspace | Out-Null }
Step 'render profiles' { cargo run -q --locked -p patchwork-cli -- render-profiles examples/aws-shop.acf --plugins examples/plugins }
Step 'shared editor snapshot' { node vendor/shared-text-editor/scripts/verify-snapshot.mjs }
Step 'reference index' { python -I scripts/check_reference_index.py }
Step 'lean (lake build)' { Push-Location proofs; & $lake build; $code = $LASTEXITCODE; Pop-Location; $global:LASTEXITCODE = $code }
Step 'bend kernels' { Get-ChildItem analysis/bend -Filter *.bend | ForEach-Object { bend run-rs $_.FullName; if ($LASTEXITCODE -ne 0) { return } } }

Write-Host 'All checks passed.' -ForegroundColor Green
