# Checks the Lensed panel for Autograph without Autograph:
#   - the panel's logic (pytest): the lens index and search, what the quick controls and presets write, the write sequencer
#     against a fake Autograph that puts back edits as Autograph does, and the controller with its Autograph code against a
#     fake Autograph (wiring, selection, deletion, concurrent edits, keyed writes, the poller, a Build preset following a lens);
#   - the effect's own Lens menu, listed by the test host, against the panel's lens index and tests/data/lens_menu.json;
#   - install.ps1 and uninstall.ps1 against scratch folders (tests/test-install.ps1);
#   - that the checks can fail: each deliberate fault of panel/tests/mutants.py and of the installer list below must fail them.
# Usage: powershell -ExecutionPolicy Bypass -File plugins/ag/test-panel.ps1 [-SkipMutants]
# Needs uv (pytest is fetched for the run) and plugins/ag/build (plugins/ag/build.ps1) for the menu and installer checks.

param([switch]$SkipMutants)

$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path "$PSScriptRoot\..\..").Path
$tests = Join-Path $PSScriptRoot 'panel\tests'
$build = Join-Path $PSScriptRoot 'build'
$bundle = Join-Path $build 'ofx\lensed_autograph.ofx.bundle'
$testhost = Join-Path $build 'cmake\lensed_autograph_testhost.exe'
$failures = 0

Push-Location $repo
try {
    Write-Host '== Panel logic (pytest)'
    & uv run --no-project --with pytest python -I -m pytest -q -p no:cacheprovider $tests
    if ($LASTEXITCODE -ne 0) { Write-Host 'FAIL panel tests'; $failures++ }

    Write-Host "== The effect's Lens menu against the panel's lens index"
    if (-not (Test-Path $testhost)) { Write-Host 'FAIL the test host is not built: run plugins/ag/build.ps1'; $failures++ }
    else {
        $job = Join-Path $build 'test\lens_menu_job.txt'
        $menu = Join-Path $build 'test\lens_menu.txt'
        New-Item -ItemType Directory -Force (Split-Path $job) | Out-Null
        Set-Content -Encoding ascii $job 'print-options lens'
        # Through cmd, so the test host's UTF-8 lines reach the file as bytes (PowerShell would decode them in the console's code page).
        & cmd /c "`"$testhost`" --job `"$bundle`" `"$job`" --host `"net.maxon.Autograph 2027`" --autograph > `"$menu`" 2>&1"
        & uv run --no-project python -I (Join-Path $tests 'check_menu.py') $menu (Join-Path $bundle 'Contents\Resources\lenses')
        if ($LASTEXITCODE -ne 0) { $failures++ }
    }

    Write-Host '== Installer (scratch folders)'
    & powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot 'tests\test-install.ps1')
    if ($LASTEXITCODE -ne 0) { Write-Host 'FAIL installer tests'; $failures++ }

    if (-not $SkipMutants) {
        Write-Host '== Each deliberate fault of the panel fails the tests'
        & uv run --no-project --with pytest python -I (Join-Path $tests 'mutants.py')
        if ($LASTEXITCODE -ne 0) { Write-Host 'FAIL a fault went unnoticed'; $failures++ }

        Write-Host '== Each deliberate fault of the installer fails its tests'
        $installer = Get-Content (Join-Path $PSScriptRoot 'install.ps1') -Raw
        $faults = [ordered]@{
            'the mark is written after the copy, so an unfinished copy is not recognised' = @("    Write-Marker `$new `$what                     # first, so a copy that stops halfway is still recognised as this script's`n    Get-ChildItem -LiteralPath `$src -Force | Copy-Item -Destination `$new -Recurse -Force`n    Get-ChildItem -LiteralPath `$new -Recurse -Directory -Filter '__pycache__' | Remove-Item -Recurse -Force`n    if", "    Get-ChildItem -LiteralPath `$src -Force | Copy-Item -Destination `$new -Recurse -Force`n    Get-ChildItem -LiteralPath `$new -Recurse -Directory -Filter '__pycache__' | Remove-Item -Recurse -Force`n    if (`$env:LENSED_INSTALL_TEST_STOP -ne 'after-copy') { Write-Marker `$new `$what }`n    if")
            'a leftover of an interrupted run is never cleaned'                          = @(('    $name = Split-Path $dst -Leaf' + "`n" + '    $new = Join-Path $stageParent ($NewPrefix + $name)' + "`n" + '    $old = Join-Path $stageParent ($OldPrefix + $name)' + "`n" + '    if (Test-Path -LiteralPath $new) {'), ('    $name = Split-Path $dst -Leaf' + "`n" + '    $new = Join-Path $stageParent ($NewPrefix + $name)' + "`n" + '    $old = Join-Path $stageParent ($OldPrefix + $name)' + "`n" + '    return' + "`n" + '    if (Test-Path -LiteralPath $new) {'))
            'a drive root is quoted with its backslash escaping the quote'                = @("return '`"' + (`$text -replace '(\\+)`$', '`$1`$1') + '`"'", "return '`"' + `$text + '`"'")
            'a foreign folder is replaced without -Force'                                 = @(('    if (Test-Ours $path) { return $true }' + "`n" + '    if ($Force)'), ('    return $true' + "`n" + '    if ($Force)'))
        }
        $caught = 0
        foreach ($what in $faults.Keys) {
            $pair = $faults[$what]
            $count = ([regex]::Matches($installer, [regex]::Escape($pair[0]))).Count
            if ($count -ne 1) { Write-Host "STALE  $what (the text to change is in install.ps1 $count times)"; $failures++; continue }
            $dir = Join-Path $build 'test\installer mutant'
            if (Test-Path $dir) { Remove-Item $dir -Recurse -Force }
            New-Item -ItemType Directory -Force $dir | Out-Null
            Set-Content -Encoding utf8 (Join-Path $dir 'install.ps1') $installer.Replace($pair[0], $pair[1])
            Copy-Item (Join-Path $PSScriptRoot 'uninstall.ps1') $dir
            & powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot 'tests\test-install.ps1') -Installer (Join-Path $dir 'install.ps1') *> $null
            if ($LASTEXITCODE -ne 0) { Write-Host "caught $what"; $caught++ } else { Write-Host "MISSED $what"; $failures++ }
            Remove-Item $dir -Recurse -Force
        }
        Write-Host "$caught of $($faults.Count) installer faults caught"
    }
} finally {
    Pop-Location
}

if ($failures) { Write-Host "plugins/ag/test-panel.ps1: $failures failures"; exit 1 }
Write-Host 'plugins/ag/test-panel.ps1: all passed'
