# Builds the C ABI, the C test, the OpenFX bundle, and the test host, then checks each against lensed render of the same scene.
# Usage: powershell -ExecutionPolicy Bypass -File plugins/ofx/test.ps1 [-SkipBuild]
# Everything is written under plugins/ofx/build; the bundle is plugins/ofx/build/cmake/lensed.ofx.bundle.

param([switch]$SkipBuild)

$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path "$PSScriptRoot\..\..").Path
$engine = Join-Path $repo 'engine'
$build = Join-Path $PSScriptRoot 'build'
$release = Join-Path $engine 'target\release'
New-Item -ItemType Directory -Force $build | Out-Null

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

if (-not $SkipBuild) {
    Step 'cargo build (lensed-ffi, lensed-cli, reference example)'
    Run cargo @('build', '--release', '-p', 'lensed-ffi', '-p', 'lensed-cli') $engine
    Run cargo @('build', '--release', '-p', 'lensed-ffi', '--example', 'reference') $engine
}
$lensed = Join-Path $release 'lensed.exe'
$reference = Join-Path $release 'examples\reference.exe'

# Beauty sum of a lensed render, from its --stats file.
function BeautySum([string[]]$arguments, $name) {
    $out = Join-Path $build $name
    $stats = Join-Path $out 'stats.json'
    Run $lensed (@('render') + $arguments + @('--out', $out, '--layers', 'primary', '--stats', $stats))
    return [double](Get-Content $stats -Raw | ConvertFrom-Json).layers.beauty.sum
}

Step 'C test: the Double Gauss with one emitter through lensed.h'
$rig = Join-Path $build 'emitter_rig.json'
Run $reference @('gate-rig', 'emitter', $rig)
$sum = BeautySum @('--rig', $rig, '--emitter', '6,4,24,0.3', '--frame', '3') 'ref-emitter'
Write-Host "lensed render beauty sum: $sum"
$ctest = Join-Path $build 'lensed_test.exe'
Run cl.exe @('/nologo', '/O2', '/MD', '/W4', "/I$engine\lensed-ffi\include", "$engine\lensed-ffi\tests\c\lensed_test.c", "/Fo$build\lensed_test.obj", "/Fe$ctest", '/link', "$release\lensed_ffi.dll.lib")
Copy-Item (Join-Path $release 'lensed_ffi.dll') $build -Force
Run $ctest @($rig, $sum.ToString('R', [Globalization.CultureInfo]::InvariantCulture))

Step 'OpenFX bundle and test host'
$cmakeDir = Join-Path $build 'cmake'
if (-not $SkipBuild) {
    Run cmake @('-S', $PSScriptRoot, '-B', $cmakeDir, '-G', 'NMake Makefiles', '-DCMAKE_BUILD_TYPE=Release')
    Run cmake @('--build', $cmakeDir)
}
$bundle = Join-Path $cmakeDir 'lensed.ofx.bundle'

# The bundle ships the lens files of the repository alone, never those of a collection folder a working copy links to.
$lenses = Join-Path $bundle 'Contents\Resources\lenses'
$tracked = @{}
Push-Location $repo
try { git ls-files lenses | ForEach-Object { $tracked[$_.ToLower()] = $true } } catch { } finally { Pop-Location }
# A copy of the repository that git does not track, such as an export, is checked against the lens files it holds.
if ($tracked.Count -eq 0) {
    Get-ChildItem (Join-Path $repo 'lenses') -Recurse -File |
        ForEach-Object { $tracked[('lenses/' + $_.FullName.Substring((Join-Path $repo 'lenses').Length + 1).Replace('\', '/')).ToLower()] = $true }
}
$shipped = Get-ChildItem $lenses -Recurse -File
$extra = $shipped | Where-Object { -not $tracked.ContainsKey(('lenses/' + $_.FullName.Substring($lenses.Length + 1).Replace('\', '/')).ToLower()) }
if ($extra) { throw "the repository does not track $($extra.Count) of the bundle's lens files, the first $($extra[0].FullName)" }
Write-Host "bundle lenses: $($shipped.Count) files, all tracked"

Step 'Test host: two bright discs through the bundle'
$dgauss = Join-Path $build 'discs_rig.json'
# The disc rig is the Double Gauss with the ghost energy cull off, so ghosts of a source near the frame edge stay visible for the tracking case.
# Python rewrites the JSON because ConvertTo-Json does not round trip the rig faithfully.
$dgaussSource = Join-Path $repo 'lenses\dgauss.50mm.json'
& py -c "import json,sys; d=json.load(open(sys.argv[1], encoding='utf-8')); d['ghosts']['minEnergy']=0; json.dump(d, open(sys.argv[2], 'w', encoding='utf-8'), indent=2)" $dgaussSource $dgauss
if ($LASTEXITCODE -ne 0) { throw "writing $dgauss failed" }
$discs = Join-Path $build 'discs'
$threshold = '4'
$frame = '7'
Run $reference @('discs', $dgauss, '960', '640', $threshold, $frame, $discs)
$sum = BeautySum @((Join-Path $discs 'discs.lensedscene.json')) 'ref-discs'
Write-Host "lensed render beauty sum: $sum"
# The test host sees the fixture pack in a studio folder of its own, and a user folder of its own that is empty, never this machine's.
$packRoot = Join-Path $build 'packroot'
$userData = Join-Path $build 'appdata'
Remove-Item -Recurse -Force $packRoot, $userData -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force (Join-Path $packRoot 'packs'), $userData | Out-Null
Copy-Item -Recurse (Join-Path $repo 'tests\fixtures\packs\lensed-test.fixture') (Join-Path $packRoot 'packs')
$saved = @{ LENSED_LENS_PATH = $env:LENSED_LENS_PATH; APPDATA = $env:APPDATA }
$env:LENSED_LENS_PATH = $packRoot
$env:APPDATA = $userData
try {
    Run (Join-Path $cmakeDir 'lensed_ofx_testhost.exe') @($bundle, (Join-Path $discs 'discs.raw'), $dgauss, $threshold, $frame, $sum.ToString('R', [Globalization.CultureInfo]::InvariantCulture))
} finally {
    $env:LENSED_LENS_PATH = $saved.LENSED_LENS_PATH
    $env:APPDATA = $saved.APPDATA
}

Write-Host 'plugins/ofx/test.ps1: all checks passed'
