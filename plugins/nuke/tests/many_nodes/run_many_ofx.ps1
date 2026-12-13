# Many Lensed instances in one OpenFX host process, without Nuke: lensed_ofx_testhost --many on a bundle, beside vram_sampler.ps1, for N in steps.
# Opens a GPU device: run it with nothing else on the GPU, one run at a time.
# Safety as run_many_nodes.ps1: the sampler kills the host by its PID at -MaxDedicatedGB dedicated GPU memory or under -MinFreeGB available memory, each step is killed after -StepSeconds, and N past -SafeCounts runs only when a line through the last two peaks predicts it fits.
param(
    [int[]]$SafeCounts = @(1, 5, 10),
    [int[]]$PredictedCounts = @(25, 50),
    [int]$Width = 1280,
    [int]$Height = 720,
    [ValidateSet("same", "mixed")][string]$Lenses = "mixed",
    [Parameter(Mandatory = $true)][string]$Bundle,
    [Parameter(Mandatory = $true)][string]$Out,
    # The test host that plugins\ofx\test.ps1 builds; lensed_ofx_testhost.exe beside the bundle when empty.
    [string]$HostExe = "",
    # The lens folder; the bundle's own when empty.
    [string]$LensDir = "",
    # LENSED_ENGINES for the host; unset when empty.
    [string]$Engines = "",
    [double]$MaxDedicatedGB = 11,
    [double]$MinFreeGB = 8,
    [int]$StepSeconds = 1200
)

$ErrorActionPreference = "Stop"
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
if (-not $HostExe) { $HostExe = Join-Path $Bundle "lensed_ofx_testhost.exe" }
if (-not $LensDir) { $LensDir = Join-Path $Bundle "lensed.ofx.bundle\Contents\Resources\lenses" }
$sampler = Join-Path $here "vram_sampler.ps1"
if ($Engines) { $env:LENSED_ENGINES = $Engines } else { Remove-Item Env:\LENSED_ENGINES -ErrorAction SilentlyContinue }
$names = if ($Lenses -eq "same") { @("dgauss.50mm.json") } else {
    @("dgauss.50mm.json", "masterprime-2004.50mm.json", "cooke-anamorphic-zoom-2013.40mm.json", "distagon-1973.28mm.json", "planar-1973.85mm.json", "summicron-1976.50mm.json", "superspeed-1975.35mm.json", "nikon-e-tele-1979.135mm.json")
}
$rigs = ($names | ForEach-Object { (Join-Path $LensDir $_).Replace("\", "/") }) -join ","
New-Item -ItemType Directory -Force $Out | Out-Null

function Get-Prediction($done, [int]$n, [string]$col) {
    $pts = @($done | Sort-Object n | Select-Object -Last 2)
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
        if ($gpu -gt $MaxDedicatedGB * 1024 -or $ram -gt ($freeAtStart - $MinFreeGB * 1024)) {
            $summary += [pscustomobject]@{ n = $n; status = "not run: predicted $([math]::Round($gpu / 1024, 1)) GB GPU, $([math]::Round($ram / 1024, 1)) GB RAM" }
            continue
        }
    }
    $dir = Join-Path $Out ("n{0:D3}" -f $n)
    Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $dir
    New-Item -ItemType Directory -Force (Join-Path $dir "outputs") | Out-Null
    $pidFile = Join-Path $dir "host.pid"
    $stop = Join-Path $dir "sampler.stop"
    $killed = Join-Path $dir "killed.txt"
    $samples = Join-Path $dir "samples.csv"
    $s = Start-Process -FilePath "powershell" -ArgumentList @("-NoProfile", "-ExecutionPolicy", "Bypass", "-File", "`"$sampler`"", "-PidFile", "`"$pidFile`"", "-Out", "`"$samples`"", "-Stop", "`"$stop`"", "-Killed", "`"$killed`"", "-MaxDedicatedGB", "$MaxDedicatedGB", "-MinFreeGB", "$MinFreeGB") -NoNewWindow -PassThru
    $p = Start-Process -FilePath $HostExe -ArgumentList @("--many", "`"$Bundle`"", "$n", "$Width", "$Height", "`"$rigs`"", "`"$dir`"") -NoNewWindow -PassThru -RedirectStandardOutput (Join-Path $dir "host.log") -RedirectStandardError (Join-Path $dir "host.err")
    $null = $p.Handle
    $timedOut = -not $p.WaitForExit($StepSeconds * 1000)
    if ($timedOut) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue; $p.WaitForExit(30000) | Out-Null }
    New-Item -ItemType File -Force $stop | Out-Null
    $s.WaitForExit(60000) | Out-Null

    $status = "done"
    if (Test-Path $killed) { $status = "stopped: " + (Get-Content $killed -Raw).Trim() }
    elseif ($timedOut) { $status = "stopped: over $StepSeconds s" }
    elseif ($p.ExitCode -ne 0) { $status = "failed ($($p.ExitCode))" }
    $row = [ordered]@{ n = $n; width = $Width; height = $Height; engines = $(if ($Engines) { $Engines } else { "default" }); status = $status }
    $phasesPath = Join-Path $dir "phases.csv"
    if (Test-Path $phasesPath) {
        $ph = @(Import-Csv $phasesPath)
        foreach ($r in $ph) { if ($r.phase -ne "start") { $row["$($r.phase)_s"] = [double]$r.seconds } }
        $row["host_peak_private_mb"] = ($ph | ForEach-Object { [double]$_.peak_private_mb } | Measure-Object -Maximum).Maximum
    }
    if (Test-Path $samples) {
        $all = @(Import-Csv $samples)
        if ($all.Count) {
            $row["peak_dedicated_mb"] = [math]::Round((($all | ForEach-Object { [double]$_.dedicated_bytes } | Measure-Object -Maximum).Maximum) / 1MB, 1)
            $row["peak_shared_mb"] = [math]::Round((($all | ForEach-Object { [double]$_.shared_bytes } | Measure-Object -Maximum).Maximum) / 1MB, 1)
            $row["peak_private_mb"] = [math]::Round((($all | ForEach-Object { [double]$_.private_bytes } | Measure-Object -Maximum).Maximum) / 1MB, 1)
            $row["min_available_mb"] = ($all | ForEach-Object { [double]$_.available_mb } | Measure-Object -Minimum).Minimum
        }
    }
    $summary += [pscustomobject]$row
    $summary | ConvertTo-Json -Depth 3 | Set-Content -Encoding utf8 (Join-Path $Out "summary.json")
    if ($status -ne "done") { break }
}
$summary | ConvertTo-Json -Depth 3 | Set-Content -Encoding utf8 (Join-Path $Out "summary.json")
$summary | Format-List
