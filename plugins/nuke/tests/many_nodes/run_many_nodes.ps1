# Many Lensed nodes in one Nuke script: for each N, builds the script in one Nuke process, then opens and renders it in a fresh one beside vram_sampler.ps1, and writes summary.csv.
# Runs Nuke, which opens a GPU device: run it with nothing else on the GPU, one run at a time.
# Safety: the sampler kills the measured Nuke process when its dedicated GPU memory passes -MaxDedicatedGB or the machine's available memory falls under -MinFreeGB; each Nuke process is killed after -StepSeconds; N past -SafeCounts runs only when the peaks of the steps before predict it fits under both limits, else its row reads "not run: predicted ...".
param(
    [int[]]$SafeCounts = @(1, 5, 10),
    [int[]]$PredictedCounts = @(25, 50),
    [int]$Width = 1280,
    [int]$Height = 720,
    [ValidateSet("same", "mixed")][string]$Lenses = "mixed",
    [ValidateSet("multiple", "each")][string]$Render = "multiple",
    # The folder for the run; out\many_nodes\baseline of the repository when empty.
    [string]$Out = "",
    # The Nuke executable; the NUKE_EXE environment variable when empty.
    [string]$Nuke = $env:NUKE_EXE,
    # The repository; the one this script is in when empty.
    [string]$Repo = "",
    # The folder holding lensed.ofx.bundle; the repository build when empty.
    [string]$Bundle = "",
    # A HOME folder for the Nuke run, where ~/.nuke/init.py loads only this build's plugin.
    [string]$NukeHome = "",
    # LENSED_ENGINES for the measured process; unset when empty.
    [string]$Engines = "",
    # An earlier run's folder: each N's renders are compared with its renders.
    [string]$CompareWith = "",
    [double]$MaxDedicatedGB = 11,
    [double]$MinFreeGB = 8,
    [int]$StepSeconds = 1200
)

$ErrorActionPreference = "Stop"
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
if (-not $Repo) { $Repo = (Resolve-Path (Join-Path $here "..\..\..\..")).Path }
if (-not $Out) { $Out = Join-Path $Repo "out\many_nodes\baseline" }
if (-not $Nuke -or -not (Test-Path $Nuke)) { throw "Pass -Nuke with the path of the Nuke executable, or set NUKE_EXE." }
$script = Join-Path $here "many_nodes.py"
$sampler = Join-Path $here "vram_sampler.ps1"
if (-not $Bundle) { $Bundle = Join-Path $Repo "plugins\ofx\build\cmake" }
$env:NUKE_PATH = "$Repo\plugins\nuke;$Bundle"
$env:OFX_PLUGIN_PATH = $Bundle
if ($NukeHome) {
    New-Item -ItemType Directory -Force $NukeHome | Out-Null
    $env:HOME = $NukeHome
    $env:USERPROFILE = $NukeHome
}
if ($Engines) { $env:LENSED_ENGINES = $Engines } else { Remove-Item Env:\LENSED_ENGINES -ErrorAction SilentlyContinue }
New-Item -ItemType Directory -Force $Out | Out-Null

# Runs Nuke with the harness and waits at most StepSeconds; returns the exit code, or "timeout" after killing it.
function Invoke-Nuke([string[]]$NukeArgs, [string]$Log) {
    $p = Start-Process -FilePath $Nuke -ArgumentList (@("-ti", "`"$script`"") + $NukeArgs) -NoNewWindow -PassThru -RedirectStandardOutput $Log -RedirectStandardError "$Log.err"
    if (-not $p.WaitForExit($StepSeconds * 1000)) {
        Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
        $p.WaitForExit(30000) | Out-Null
        return "timeout"
    }
    return $p.ExitCode
}

function Get-PhasePeaks($marks, $samples) {
    $rows = @()
    for ($i = 1; $i -lt $marks.Count; $i++) {
        $a = [int64]($marks[$i - 1].t * 1000)
        $b = [int64]($marks[$i].t * 1000)
        $in = @($samples | Where-Object { [int64]$_.t_ms -ge $a -and [int64]$_.t_ms -le $b })
        $max = { param($col) if ($in.Count) { ($in | ForEach-Object { [double]$_.$col } | Measure-Object -Maximum).Maximum } else { 0 } }
        $rows += [pscustomobject]@{
            phase = $marks[$i].phase
            seconds = [math]::Round(($b - $a) / 1000.0, 3)
            peak_dedicated_mb = [math]::Round((& $max "dedicated_bytes") / 1MB, 1)
            peak_shared_mb = [math]::Round((& $max "shared_bytes") / 1MB, 1)
            peak_private_mb = [math]::Round((& $max "private_bytes") / 1MB, 1)
            end_private_mb = [math]::Round($marks[$i].mem.private / 1MB, 1)
        }
    }
    return $rows
}

# The peak at N from the two steps before it, as a line through their peaks; one step before predicts proportionally to N.
function Get-Prediction($done, [int]$n, [string]$col) {
    $pts = @($done | Where-Object { $_.$col -is [double] -or $_.$col -is [int] -or $_.$col -is [decimal] } | Sort-Object n | Select-Object -Last 2)
    if ($pts.Count -eq 0) { return [double]::PositiveInfinity }
    if ($pts.Count -eq 1) { return [double]$pts[0].$col * $n / [math]::Max(1, $pts[0].n) }
    $slope = ([double]$pts[1].$col - [double]$pts[0].$col) / [math]::Max(1, $pts[1].n - $pts[0].n)
    return [double]$pts[1].$col + [math]::Max(0, $slope) * ($n - $pts[1].n)
}

$freeAtStart = [double](Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory / 1024
$summary = @()
foreach ($n in ($SafeCounts + $PredictedCounts)) {
    if ($PredictedCounts -contains $n -and -not ($SafeCounts -contains $n)) {
        $done = @($summary | Where-Object { $_.status -eq "done" })
        $gpu = Get-Prediction $done $n "peak_dedicated_mb"
        $ram = Get-Prediction $done $n "peak_private_mb"
        $ramLimit = $freeAtStart - $MinFreeGB * 1024
        if ($gpu -gt $MaxDedicatedGB * 1024 -or $ram -gt $ramLimit) {
            $summary += [pscustomobject]@{ n = $n; status = "not run: predicted $([math]::Round($gpu / 1024, 1)) GB GPU, $([math]::Round($ram / 1024, 1)) GB RAM" }
            continue
        }
    }
    $dir = Join-Path $Out ("n{0:D3}" -f $n)
    New-Item -ItemType Directory -Force $dir | Out-Null
    $code = Invoke-Nuke @("build", "$n", "`"$dir`"", "$Width", "$Height", $Lenses) (Join-Path $dir "build.log")
    if ("$code" -ne "0") { $summary += [pscustomobject]@{ n = $n; status = "build failed ($code)" }; break }

    $pidFile = Join-Path $dir "nuke.pid"
    $stop = Join-Path $dir "sampler.stop"
    $killed = Join-Path $dir "killed.txt"
    $samples = Join-Path $dir "samples.csv"
    Remove-Item -ErrorAction SilentlyContinue $pidFile, $stop, $samples, $killed, (Join-Path $dir "measure.json")
    $env:LENSED_OFX_LOG = Join-Path $dir "ofx.log"
    Remove-Item -ErrorAction SilentlyContinue $env:LENSED_OFX_LOG
    $s = Start-Process -FilePath "powershell" -ArgumentList @("-NoProfile", "-ExecutionPolicy", "Bypass", "-File", "`"$sampler`"", "-PidFile", "`"$pidFile`"", "-Out", "`"$samples`"", "-Stop", "`"$stop`"", "-Killed", "`"$killed`"", "-MaxDedicatedGB", "$MaxDedicatedGB", "-MinFreeGB", "$MinFreeGB") -NoNewWindow -PassThru
    $code = Invoke-Nuke @("measure", "`"$dir\many_$n.nk`"", "`"$dir`"", $Render) (Join-Path $dir "measure.log")
    New-Item -ItemType File -Force $stop | Out-Null
    $s.WaitForExit(60000) | Out-Null
    Remove-Item Env:\LENSED_OFX_LOG

    $status = "done"
    if (Test-Path $killed) { $status = "stopped: " + (Get-Content $killed -Raw).Trim() }
    elseif ("$code" -eq "timeout") { $status = "stopped: over $StepSeconds s" }
    elseif ("$code" -ne "0") { $status = "failed ($code)" }
    $row = [ordered]@{ n = $n; width = $Width; height = $Height; status = $status }
    $mpath = Join-Path $dir "measure.json"
    if ((Test-Path $mpath) -and (Test-Path $samples)) {
        $m = Get-Content $mpath -Raw | ConvertFrom-Json
        $rows = Get-PhasePeaks $m.marks (Import-Csv $samples)
        $rows | Export-Csv -NoTypeInformation (Join-Path $dir "phases.csv")
        foreach ($r in $rows) { $row["$($r.phase)_s"] = $r.seconds }
        $all = Import-Csv $samples
        $row["peak_dedicated_mb"] = [math]::Round((($all | ForEach-Object { [double]$_.dedicated_bytes } | Measure-Object -Maximum).Maximum) / 1MB, 1)
        $row["peak_shared_mb"] = [math]::Round((($all | ForEach-Object { [double]$_.shared_bytes } | Measure-Object -Maximum).Maximum) / 1MB, 1)
        $row["peak_private_mb"] = [math]::Round((($all | ForEach-Object { [double]$_.private_bytes } | Measure-Object -Maximum).Maximum) / 1MB, 1)
        $row["min_available_mb"] = ($all | ForEach-Object { [double]$_.available_mb } | Measure-Object -Minimum).Minimum
        $row["missing_outputs"] = @($m.missingOutputs).Count
    }
    $row["plugin_renders"] = @(Select-String -Path (Join-Path $dir "ofx.log") -Pattern "^frame \d+ times:" -ErrorAction SilentlyContinue).Count
    if ($CompareWith -and $status -eq "done") {
        $cmpCode = Invoke-Nuke @("compare", "`"$(Join-Path $CompareWith ("n{0:D3}" -f $n))\renders`"", "`"$dir\renders`"") (Join-Path $dir "compare.log")
        $row["compare"] = if ("$cmpCode" -eq "0") { "same" } else { "differs" }
    }
    $summary += [pscustomobject]$row
    $summary | Export-Csv -NoTypeInformation -Force (Join-Path $Out "summary.csv")
    if ($status -ne "done") { break }
}
$summary | Export-Csv -NoTypeInformation -Force (Join-Path $Out "summary.csv")
$summary | ConvertTo-Json -Depth 3 | Set-Content -Encoding utf8 (Join-Path $Out "summary.json")
$summary | Format-List
