# Checks plugins/ag/install.ps1 and uninstall.ps1 against scratch folders (paths with spaces), never the real ones:
# a fresh install, an upgrade, runs stopped after the copy and between the renames and the run after each, a foreign folder
# with and without -Force, a trailing backslash through the elevated relaunch's command line, the refusal while a process
# named Autograph runs, and uninstall.
# Usage: powershell -ExecutionPolicy Bypass -File plugins/ag/tests/test-install.ps1 [-Installer <a copy of install.ps1>]
# Needs plugins/ag/build (plugins/ag/build.ps1). Exit status 1 on any failure.

param([string]$Installer = '')

$ErrorActionPreference = 'Stop'
$ag = Split-Path -Parent $PSScriptRoot
if (-not $Installer) { $Installer = Join-Path $ag 'install.ps1' }
$Installer = (Resolve-Path $Installer).Path
$root = Join-Path $ag 'build\test install\scratch dir'
$build = Join-Path $ag 'build'
$failures = 0
function Ok($text) { Write-Host "ok   $text" }
function Bad($text) { Write-Host "FAIL $text"; $script:failures++ }
function Check($cond, $text) { if ($cond) { Ok $text } else { Bad $text } }

if (-not (Test-Path (Join-Path $ag 'build\panel\lensed_autograph\init.py')) -or -not (Test-Path (Join-Path $ag 'build\ofx\lensed_autograph.ofx.bundle'))) {
    Write-Host 'FAIL plugins/ag/build has no bundle or staged panel: run plugins/ag/build.ps1'
    exit 1
}
if (Test-Path $root) { Remove-Item $root -Recurse -Force }
New-Item -ItemType Directory -Force $root | Out-Null
$ofx = Join-Path $root 'OFX plug ins'
$py = Join-Path $root 'Maxon\Autograph\Python'
$bundle = Join-Path $ofx 'lensed_autograph.ofx.bundle'
$panel = Join-Path $py 'lensed_autograph'

# Every run looks for a stand-in process name instead of Autograph (install.ps1's test switch), so these checks hold while a
# real Autograph runs; the refusal itself is checked twice below: with the stand-in, and with the real name.
$env:LENSED_INSTALL_TEST_PROCESS_NAME = 'LensedInstallTestStandIn'
function Run([string[]]$extra, $stop = '') {
    $ErrorActionPreference = 'Continue'
    if ($stop) { $env:LENSED_INSTALL_TEST_STOP = $stop } else { Remove-Item Env:LENSED_INSTALL_TEST_STOP -ErrorAction SilentlyContinue }
    $out = & powershell -NoProfile -ExecutionPolicy Bypass -File $Installer -OfxDir $ofx -PythonDir $py -From $build @extra 2>&1 | Out-String
    $code = $LASTEXITCODE
    Remove-Item Env:LENSED_INSTALL_TEST_STOP -ErrorAction SilentlyContinue
    return @{ code = $code; out = $out }
}
function Leftovers { return @(Get-ChildItem -Force $ofx, (Split-Path $py -Parent) -ErrorAction SilentlyContinue | Where-Object { $_.Name -like '.lensed-*' }).Count }

# fresh
$r = Run @()
Check ($r.code -eq 0 -and (Test-Path "$bundle\Contents\Win64\lensed_autograph.ofx") -and (Test-Path "$panel\init.py")) 'fresh install: effect and panel in place'
Check ((Test-Path "$bundle\.lensed-install") -and (Test-Path "$panel\.lensed-install")) 'fresh install: both marked'
Check ((Leftovers) -eq 0 -and @(Get-ChildItem $panel -Recurse -Directory -Filter __pycache__).Count -eq 0) 'fresh install: no staging folder or __pycache__ left'

# upgrade
Set-Content "$panel\stray.txt" 'from an older version'
$r = Run @()
Check ($r.code -eq 0 -and -not (Test-Path "$panel\stray.txt") -and (Test-Path "$panel\init.py") -and (Leftovers) -eq 0) 'upgrade: replaced whole, nothing old left'

# stopped after the copy: the install stays as it was; the next run removes the unfinished copy
Set-Content "$panel\keep.txt" 'the install before'
$r = Run @('-PanelOnly') 'after-copy'
Check ($r.code -ne 0 -and (Test-Path "$panel\keep.txt") -and (Test-Path "$panel\init.py")) 'stopped after the copy: the previous install is untouched'
Check ((Test-Path (Join-Path (Split-Path $py -Parent) '.lensed-new-lensed_autograph'))) 'stopped after the copy: an unfinished copy is left beside it'
$r = Run @('-PanelOnly')
Check ($r.code -eq 0 -and (Leftovers) -eq 0 -and -not (Test-Path "$panel\keep.txt") -and $r.out -match 'unfinished copy') 'the next run removes the unfinished copy and installs'

# stopped between the renames: the install is aside; the next run puts it back, then installs
$r = Run @('-PanelOnly') 'between-renames'
Check ($r.code -ne 0 -and -not (Test-Path $panel) -and (Test-Path (Join-Path (Split-Path $py -Parent) '.lensed-old-lensed_autograph'))) 'stopped between the renames: the old install is aside'
$r = Run @('-PanelOnly')
Check ($r.code -eq 0 -and (Test-Path "$panel\init.py") -and (Leftovers) -eq 0 -and $r.out -match 'put back the previous panel') 'the next run puts the old install back, then installs'

# a foreign folder
Remove-Item "$panel\.lensed-install"
$r = Run @('-PanelOnly')
Check ($r.code -eq 3 -and -not (Test-Path "$panel\.lensed-install")) 'a foreign panel folder is refused without -Force'
$r = Run @('-PanelOnly', '-Uninstall')
Check ($r.code -eq 3 -and (Test-Path $panel)) 'a foreign panel folder is not uninstalled without -Force'
$r = Run @('-PanelOnly', '-Force')
Check ($r.code -eq 0 -and (Test-Path "$panel\.lensed-install") -and $r.out -match 'replacing it') 'with -Force it is replaced, and says so'

# a trailing backslash through the elevated relaunch's command line (run here without elevation: the folder is writable)
# (called through -Command with single quotes: a trailing backslash before a double quote on this command line would itself swallow the quote)
$line = & powershell -NoProfile -ExecutionPolicy Bypass -Command "& '$Installer' -OfxDir '$ofx\' -PythonDir '$py' -From '$build' -Uninstall -Force -ShowElevation"
$p = Start-Process powershell -ArgumentList $line -Wait -PassThru -NoNewWindow
Check ($p.ExitCode -eq 0 -and -not (Test-Path $bundle) -and (Test-Path $panel)) "the relaunch's command line keeps the folder and the switches after it: $line"
$rootLine = & powershell -NoProfile -ExecutionPolicy Bypass -Command "& '$Installer' -OfxDir 'C:\' -PythonDir '$py' -From '$build' -Uninstall -ShowElevation"
Check ($rootLine -match '-OfxDir "C:\\\\" ') "a drive root keeps its backslash, doubled before the quote: $rootLine"
$r = Run @('-EffectOnly')
Check ($r.code -eq 0 -and (Test-Path "$bundle\.lensed-install")) 'effect installed again'
# the same folder passed the broken way is refused with a plain message, not used
$o = & powershell -NoProfile -ExecutionPolicy Bypass -File $Installer -OfxDir ($ofx + '\') -PythonDir $py -From $build -EffectOnly -Uninstall 2>&1 | Out-String
Check ($LASTEXITCODE -eq 7 -and (Test-Path $bundle) -and $o -match 'trailing backslash') 'a folder that swallowed its closing quote is refused, nothing removed'

# refused while the watched process runs: the stand-in name, then the real name (a process named Autograph-..., which also
# refuses when a real Autograph runs, as it should)
foreach ($pair in @(@('LensedInstallTestStandIn.exe', 'LensedInstallTestStandIn'), @('Autograph-test-dummy.exe', ''))) {
    $dummy = Join-Path $root $pair[0]
    Copy-Item "$env:SystemRoot\System32\PING.EXE" $dummy
    $proc = Start-Process $dummy -ArgumentList '-n', '30', '127.0.0.1' -WindowStyle Hidden -PassThru
    try {
        Set-Content "$panel\keep.txt" 'x'
        if (-not $pair[1]) { Remove-Item Env:LENSED_INSTALL_TEST_PROCESS_NAME }
        $r = Run @()
        $env:LENSED_INSTALL_TEST_PROCESS_NAME = 'LensedInstallTestStandIn'
        Check ($r.code -eq 2 -and (Test-Path "$panel\keep.txt")) "refused while $($pair[0]) runs, nothing changed"
    } finally {
        Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
        Start-Sleep -Milliseconds 300
        Remove-Item $dummy -Force -ErrorAction SilentlyContinue
    }
}

# an OFX_PLUGIN_PATH entry that is quoted or not a path is only a note, never a failed install
$held = $env:OFX_PLUGIN_PATH
$env:OFX_PLUGIN_PATH = '"C:\Some OFX";C:\bad<name>|x;;' + $ofx
$r = Run @()
$env:OFX_PLUGIN_PATH = $held
Check ($r.code -eq 0 -and $r.out -notmatch 'only if that folder is on OFX_PLUGIN_PATH') 'odd OFX_PLUGIN_PATH entries: the install succeeds, and the folder on the path is found'

# a staging folder this script did not make is left alone without -Force
$foreign = Join-Path (Split-Path $py -Parent) '.lensed-new-lensed_autograph'
New-Item -ItemType Directory -Force $foreign | Out-Null
Set-Content (Join-Path $foreign 'mine.txt') 'not the installer''s'
$r = Run @('-PanelOnly')
Check ($r.code -eq 3 -and (Test-Path (Join-Path $foreign 'mine.txt'))) 'an unmarked staging folder is left alone and the install refused'
$r = Run @('-PanelOnly', '-Force')
Check ($r.code -eq 0 -and -not (Test-Path $foreign) -and (Test-Path "$panel\init.py")) 'with -Force it is removed, and the install goes on'


# uninstall
$r = & powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path (Split-Path $Installer) 'uninstall.ps1') -OfxDir $ofx -PythonDir $py 2>&1 | Out-String
Check ($LASTEXITCODE -eq 0 -and -not (Test-Path $bundle) -and -not (Test-Path $panel) -and (Leftovers) -eq 0) 'uninstall removes both'

Remove-Item Env:LENSED_INSTALL_TEST_PROCESS_NAME -ErrorAction SilentlyContinue
Remove-Item (Split-Path $root -Parent) -Recurse -Force
if ($failures) { Write-Host "test-install.ps1: $failures failures"; exit 1 }
Write-Host 'test-install.ps1: all passed'
