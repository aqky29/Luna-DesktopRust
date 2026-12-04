$ErrorActionPreference = "Stop"
$scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
Set-Location $scriptDir

$llvmBin = Get-ChildItem "$env:LOCALAPPDATA\llvm-mingw" -Directory -ErrorAction SilentlyContinue |
    ForEach-Object { Join-Path $_.FullName "bin" } |
    Where-Object { Test-Path (Join-Path $_ "x86_64-w64-mingw32-clang.exe") } |
    Select-Object -First 1

if ($llvmBin) {
    $env:PATH = "$llvmBin;$env:PATH"
}

$exe = Join-Path $scriptDir "target\debug\luna-desktop.exe"
if (-not (Test-Path $exe) -or $args -contains "--build") {
    Write-Host "Building Luna Desktop (Rust + GPUI)..."
    & cargo +stable-x86_64-pc-windows-gnullvm build -p luna-app
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

Write-Host "Launching Luna Desktop..."
& $exe
