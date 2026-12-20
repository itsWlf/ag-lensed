# Builds the Lensed effect for Autograph: the engine's static library, then the OpenFX bundle and its test host, then stages the Lensed panel.
# Usage: powershell -ExecutionPolicy Bypass -File plugins/ag/build.ps1 [-SkipEngine] [-Clean]
# The bundle is plugins/ag/build/ofx/lensed_autograph.ofx.bundle, alone in its folder, so OFX_PLUGIN_PATH can name that folder; the CMake build is plugins/ag/build/cmake.
# Needs Rust (cargo) and the Visual Studio C++ build tools with CMake, as plugins/ofx does.

param([switch]$SkipEngine, [switch]$Clean)

$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path "$PSScriptRoot\..\..").Path
$engine = Join-Path $repo 'engine'
$build = Join-Path $PSScriptRoot 'build'
$cmakeDir = Join-Path $build 'cmake'
$bundle = Join-Path $build 'ofx\lensed_autograph.ofx.bundle'

function Step($text) { Write-Host "== $text" }

function Run($exe, [string[]]$arguments, $dir = $repo) {
    Push-Location $dir
    try {
        & $exe @arguments | Out-Host
        if ($LASTEXITCODE -ne 0) { throw "$exe failed with exit code $LASTEXITCODE" }
    } finally {
        Pop-Location
    }
}

# The MSVC environment of vcvars64.bat, taken into this session.
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$vs = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (-not $vs) { throw 'MSVC build tools not found' }
$vcvars = Join-Path $vs 'VC\Auxiliary\Build\vcvars64.bat'
cmd /c "`"$vcvars`" >nul 2>nul && set" | ForEach-Object {
    if ($_ -match '^([^=]+)=(.*)$') { Set-Item -Path "env:$($matches[1])" -Value $matches[2] }
}
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"

if ($Clean) { Remove-Item -Recurse -Force $build -ErrorAction SilentlyContinue }
New-Item -ItemType Directory -Force $build | Out-Null

if (-not $SkipEngine) {
    Step 'cargo build (lensed-ffi, lensed-cli)'
    Run cargo @('build', '--release', '-p', 'lensed-ffi', '-p', 'lensed-cli') $engine
}

Step 'OpenFX bundle and test host'
Run cmake @('-S', (Join-Path $PSScriptRoot 'ofx'), '-B', $cmakeDir, '-G', 'NMake Makefiles', '-DCMAKE_BUILD_TYPE=Release', "-DLENSED_BUNDLE=$bundle")
Run cmake @('--build', $cmakeDir)

$binary = Join-Path $bundle 'Contents\Win64\lensed_autograph.ofx'
if (-not (Test-Path $binary)) { throw "$binary was not written" }
$kernels = @(Get-ChildItem (Join-Path $bundle 'Contents\Resources\kernels') -Filter *.wgsl).Count
$lenses = @(Get-ChildItem (Join-Path $bundle 'Contents\Resources\lenses') -Recurse -File).Count
Write-Host "bundle: $bundle ($kernels kernels, $lenses lens files)"
Write-Host "test host: $(Join-Path $cmakeDir 'lensed_autograph_testhost.exe')"

# The panel, staged as it is installed (plugins/ag/build/panel/lensed_autograph); uv with Pillow converts the lens previews.
Step 'Panel'
$stage = Join-Path $PSScriptRoot 'panel\tools\stage_panel.py'
if (Get-Command uv -ErrorAction SilentlyContinue) {
    Run uv @('run', '--no-project', '--with', 'pillow', 'python', '-I', $stage)
} else {
    Write-Warning 'uv was not found: the panel is not staged (see plugins/ag/panel/tools/stage_panel.py)'
}
