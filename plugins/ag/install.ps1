# Installs Lensed for Autograph: the effect (lensed_autograph.ofx.bundle) where Autograph looks for OpenFX plug-ins, and the
# Lensed panel (lensed_autograph) in Autograph's Python folder.
#
# Usage: powershell -ExecutionPolicy Bypass -File plugins/ag/install.ps1 [-Uninstall] [-OfxDir <folder>] [-PythonDir <folder>]
#                                                                         [-EffectOnly | -PanelOnly] [-Force]
#   -OfxDir     where the bundle goes; default the system OpenFX folder (Common Files\OFX\Plugins), which needs
#               administrator rights: only that copy asks for elevation. Another folder needs no rights, but Autograph finds it
#               only if it is on OFX_PLUGIN_PATH.
#   -PythonDir  Autograph's Python folder; default Documents\Maxon\Autograph\Python. No rights needed.
#   -Force      replace or remove a folder of the same name that this script did not install (it says what it replaces).
#   -From       the folder holding ofx\lensed_autograph.ofx.bundle and panel\lensed_autograph; default plugins/ag/build.
#
# Installs from plugins/ag/build (run plugins/ag/build.ps1 first). Refuses while Autograph runs: Autograph holds the
# plug-in open and reads the Python folder only at start.
#
# Never a missing or half install: each folder is copied in full to a staging folder beside its parent's other folders
# (".lensed-new-<name>", a name Autograph does not load), marked, and only then swapped in by renaming; the old install is
# renamed aside first (".lensed-old-<name>") and removed last. A staging or old folder an interrupted run left is recognised
# and cleaned (an old one put back when the install itself is missing) at the start of the next run.
# Every folder it installs carries a .lensed-install file; it replaces or removes only folders that carry one, unless -Force.
# The panel's staging folders sit in the Python folder's parent, since Autograph runs init.py in every folder of the Python folder.
#
# Destinations are not checked for shape (a drive root, a folder not named Python): OFX_PLUGIN_PATH may name any folder,
# and a scratch -PythonDir is how this script is tested; it says so when a destination looks unusual, and proceeds.

param(
    [switch]$Uninstall,
    [string]$OfxDir = '',
    [string]$PythonDir = '',
    [switch]$EffectOnly,
    [switch]$PanelOnly,
    [switch]$Force,
    [string]$From = '',
    [switch]$ShowElevation          # prints the command line the elevated copy would get, and stops (tests)
)

$ErrorActionPreference = 'Stop'
$BundleName = 'lensed_autograph.ofx.bundle'
$PanelName = 'lensed_autograph'
$Marker = '.lensed-install'
$NewPrefix = '.lensed-new-'
$OldPrefix = '.lensed-old-'

function Say($text) { Write-Host "install: $text" }
function Fail($text) { Write-Host "install: $text" -ForegroundColor Red }

# A folder path without a trailing separator (a drive root keeps its own: "D:\").
function Clean-Dir($path) {
    if ($path -match '"') {
        # powershell -File ... -OfxDir "D:\My OFX\" : the backslash before the closing quote kept the quote, and what followed, in the name.
        Fail "The folder $path holds a quote: on a command line, leave out the trailing backslash before a closing quote."
        exit 7
    }
    $full = [IO.Path]::GetFullPath($path)
    if ($full -match '^[A-Za-z]:\\$') { return $full }
    return $full.TrimEnd('\', '/')
}

# One argument quoted for a Windows command line: backslashes before a quote are doubled, so "D:\" stays D:\.
function Quote-Arg($text) {
    return '"' + ($text -replace '(\\+)$', '$1$1') + '"'
}

if (-not $OfxDir) { $OfxDir = Join-Path ${env:CommonProgramFiles} 'OFX\Plugins' }
if (-not $PythonDir) { $PythonDir = Join-Path ([Environment]::GetFolderPath('MyDocuments')) 'Maxon\Autograph\Python' }
$OfxDir = Clean-Dir $OfxDir
$PythonDir = Clean-Dir $PythonDir
if (-not $From) { $From = Join-Path $PSScriptRoot 'build' }
$srcBundle = Join-Path $From "ofx\$BundleName"
$srcPanel = Join-Path $From "panel\$PanelName"

# LENSED_INSTALL_TEST_PROCESS_NAME (tests only) names the process to look for in place of Autograph, so the installer tests run
# beside a real Autograph and still check the refusal (with a stand-in process of that name).
$watched = if ($env:LENSED_INSTALL_TEST_PROCESS_NAME) { '^' + [regex]::Escape($env:LENSED_INSTALL_TEST_PROCESS_NAME) } else { '^Autograph' }
$running = @(Get-Process -ErrorAction SilentlyContinue | Where-Object { $_.ProcessName -match $watched })
if ($running.Count) {
    Fail "Autograph is running (process $($running.Id -join ', ')). Quit Autograph, then run this again."
    exit 2
}

function Test-Admin {
    $id = [Security.Principal.WindowsIdentity]::GetCurrent()
    return (New-Object Security.Principal.WindowsPrincipal($id)).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

# Whether this account can write in a folder (made if missing) without elevation.
function Test-Writable($dir) {
    try {
        New-Item -ItemType Directory -Force $dir -ErrorAction Stop | Out-Null
        $probe = Join-Path $dir ('.lensed-write-test-' + [guid]::NewGuid().ToString('N'))
        Set-Content -Path $probe -Value '' -ErrorAction Stop
        Remove-Item $probe -Force
        return $true
    } catch {
        return $false
    }
}

function Test-Ours($path) { return (Test-Path -LiteralPath (Join-Path $path $Marker)) }

function Write-Marker($path, $what) {
    @{ installedBy = 'plugins/ag/install.ps1'; what = $what; time = (Get-Date).ToString('s') } | ConvertTo-Json |
        Set-Content -Encoding utf8 -LiteralPath (Join-Path $path $Marker)
}

function Remove-Folder($path) {
    if (Test-Path -LiteralPath $path) { Remove-Item -LiteralPath $path -Recurse -Force }
}

# Cleans what an interrupted run left beside the install: a staging folder goes; an old install goes, or comes back when the
# install itself is missing (the run stopped between the two renames). Only folders carrying the marker are touched.
function Repair-Leftovers($dst, $stageParent, $what) {
    $name = Split-Path $dst -Leaf
    $new = Join-Path $stageParent ($NewPrefix + $name)
    $old = Join-Path $stageParent ($OldPrefix + $name)
    if (Test-Path -LiteralPath $new) {
        if (Test-Ours $new) { Remove-Folder $new; Say "removed an unfinished copy of $what an interrupted run left ($new)" }
        else { Say "left alone ${new}: it does not carry this script's mark" }
    }
    if (Test-Path -LiteralPath $old) {
        if (-not (Test-Ours $old)) { Say "left alone ${old}: it does not carry this script's mark"; return }
        if (-not (Test-Path -LiteralPath $dst)) {
            Move-Retry $old $dst
            Say "put back the previous $what an interrupted run had moved aside"
        } else {
            Remove-Folder $old
            Say "removed the previous $what an interrupted run left ($old)"
        }
    }
}

# Renames a folder, trying again for a few seconds: a scanner (antivirus, indexing) often holds a freshly copied file for a moment,
# and Windows then refuses the rename with "access denied" (seen in the tests).
function Move-Retry($from, $to) {
    for ($i = 1; ; $i++) {
        try { Move-Item -LiteralPath $from -Destination $to -ErrorAction Stop; return }
        catch {
            if ($i -ge 8) { throw }
            Start-Sleep -Milliseconds (250 * $i)
        }
    }
}

# Copies src in full to a staging folder, marks it, then swaps it in for dst by renames.
function Install-Folder($src, $dst, $stageParent, $what) {
    $name = Split-Path $dst -Leaf
    $new = Join-Path $stageParent ($NewPrefix + $name)
    $old = Join-Path $stageParent ($OldPrefix + $name)
    # Repair-Leftovers has cleaned this script's own leftovers; what is still there does not carry its mark.
    foreach ($left in @($new, $old)) {
        if (Test-Path -LiteralPath $left) {
            if (-not $Force) {
                Fail "$left exists and was not made by this script, so it is left alone. Remove it yourself, or run again with -Force."
                exit 3
            }
            Say "removing $left, which this script did not make (-Force)"
            Remove-Folder $left
        }
    }
    New-Item -ItemType Directory -Force $new | Out-Null
    Write-Marker $new $what                     # first, so a copy that stops halfway is still recognised as this script's
    Get-ChildItem -LiteralPath $src -Force | Copy-Item -Destination $new -Recurse -Force
    Get-ChildItem -LiteralPath $new -Recurse -Directory -Filter '__pycache__' | Remove-Item -Recurse -Force
    if ($env:LENSED_INSTALL_TEST_STOP -eq 'after-copy') { throw 'test stop after the copy' }
    if (Test-Path -LiteralPath $dst) {
        Move-Retry $dst $old
    }
    if ($env:LENSED_INSTALL_TEST_STOP -eq 'between-renames') { throw 'test stop between the renames' }
    try {
        Move-Retry $new $dst
    } catch {
        if ((Test-Path -LiteralPath $old) -and -not (Test-Path -LiteralPath $dst)) { Move-Retry $old $dst }
        throw
    }
    Remove-Folder $old
}

# Checks a destination: nothing there, or a folder this script installed; otherwise refuses unless -Force.
function Assert-Ours($path, $what) {
    if (-not (Test-Path -LiteralPath $path)) { return $true }
    if (Test-Ours $path) { return $true }
    if ($Force) { Say "$what at $path was not installed by this script; replacing it (-Force)"; return $true }
    Fail "$path already exists and was not installed by this script, so it is left alone. Remove it yourself, or run again with -Force to replace it."
    return $false
}

function Remove-Ours($path, $what) {
    if (-not (Test-Path -LiteralPath $path)) { Say "$what is not installed at $path"; return $true }
    if (-not (Test-Ours $path) -and -not $Force) {
        Fail "$path was not installed by this script, so it is left alone (run with -Force to remove it anyway)."
        return $false
    }
    Remove-Folder $path
    Say "removed $what from $path"
    return $true
}

function Note-Shape($dir, $what) {
    if ($dir -match '^[A-Za-z]:\\$') { Say "note: $what is a drive root ($dir)" }
}

# The effect: in its own elevated process when the folder needs administrator rights.
function Invoke-Effect {
    $dst = Join-Path $OfxDir $BundleName
    if (-not $Uninstall -and -not (Test-Path (Join-Path $srcBundle 'Contents\Win64\lensed_autograph.ofx'))) {
        Fail "The effect is not built: $srcBundle. Run plugins/ag/build.ps1 first."
        exit 4
    }
    $elevArgs = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', (Quote-Arg $PSCommandPath), '-EffectOnly', '-OfxDir', (Quote-Arg $OfxDir), '-From', (Quote-Arg (Clean-Dir $From)))
    if ($Uninstall) { $elevArgs += '-Uninstall' }
    if ($Force) { $elevArgs += '-Force' }
    if ($ShowElevation) { Write-Output ($elevArgs -join ' '); exit 0 }
    if (-not (Test-Admin) -and -not (Test-Writable $OfxDir)) {
        # An elevated process does not see the drives the user mapped: say so instead of failing with no reason.
        foreach ($path in @($PSCommandPath, $From, $OfxDir)) {
            $root = [IO.Path]::GetPathRoot([IO.Path]::GetFullPath($path))
            $drive = if ($root -match '^[A-Za-z]:\\$') { New-Object IO.DriveInfo($root) } else { $null }
            if ($root -like '\\*' -or ($drive -and $drive.DriveType -eq 'Network')) {
                Fail "$path is on a network drive, which the elevated copy cannot see. Copy plugins/ag (with its build folder) to a local folder and run this from there."
                exit 8
            }
        }
        Say "$OfxDir needs administrator rights; Windows will ask for them for the effect's copy only"
        $p = Start-Process powershell -Verb RunAs -ArgumentList ($elevArgs -join ' ') -Wait -PassThru
        if ($p.ExitCode -ne 0) { Fail "The elevated copy of the effect failed (exit $($p.ExitCode))."; exit 5 }
        return
    }
    Note-Shape $OfxDir 'the OpenFX folder'
    New-Item -ItemType Directory -Force $OfxDir | Out-Null
    Repair-Leftovers $dst $OfxDir 'effect'
    if ($Uninstall) { if (-not (Remove-Ours $dst 'the Lensed effect')) { exit 3 }; return }
    if (-not (Assert-Ours $dst 'The Lensed effect')) { exit 3 }
    Install-Folder $srcBundle $dst $OfxDir 'effect'
    Say "effect installed: $dst"
}

function Invoke-Panel {
    $dst = Join-Path $PythonDir $PanelName
    $stageParent = Split-Path $PythonDir -Parent
    if (-not $stageParent) { Fail "The Python folder $PythonDir has no parent folder to stage the panel in."; exit 6 }
    if ((Split-Path $PythonDir -Leaf) -ne 'Python') { Say "note: $PythonDir is not a folder named Python; Autograph reads Documents\Maxon\Autograph\Python" }
    New-Item -ItemType Directory -Force $PythonDir | Out-Null
    Repair-Leftovers $dst $stageParent 'panel'
    if ($Uninstall) { if (-not (Remove-Ours $dst 'the Lensed panel')) { exit 3 }; return }
    if (-not (Test-Path (Join-Path $srcPanel 'init.py'))) {
        Fail "The panel is not staged: $srcPanel. Run plugins/ag/build.ps1 first."
        exit 4
    }
    if (-not (Assert-Ours $dst 'The Lensed panel')) { exit 3 }
    Install-Folder $srcPanel $dst $stageParent 'panel'
    Say "panel installed: $dst"
}

if (-not $PanelOnly) { Invoke-Effect }
if (-not $EffectOnly) { Invoke-Panel }

if (-not $Uninstall -and -not $EffectOnly) {
    # Only a note: an OFX_PLUGIN_PATH entry that is quoted or not a path is skipped, never a failure of the install done above.
    $onPath = $false
    foreach ($entry in ($env:OFX_PLUGIN_PATH -split ';')) {
        $e = $entry.Trim().Trim('"').Trim()
        if (-not $e) { continue }
        try {
            $full = [IO.Path]::GetFullPath($e)
            if ($full -notmatch '^[A-Za-z]:\\$') { $full = $full.TrimEnd('\', '/') }
            if ($full -eq $OfxDir) { $onPath = $true }
        } catch { }
    }
    $system = $OfxDir -eq (Clean-Dir (Join-Path ${env:CommonProgramFiles} 'OFX\Plugins'))
    if (-not $system -and -not $onPath) { Say "Autograph finds the effect in $OfxDir only if that folder is on OFX_PLUGIN_PATH." }
    Say 'start Autograph, then open Panels > Lensed'
}
exit 0
