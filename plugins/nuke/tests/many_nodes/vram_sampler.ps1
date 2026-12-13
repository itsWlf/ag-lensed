# Samples the GPU memory of one process and the machine's free memory about every half second, and stops the run when either passes its limit.
# Waits for the process id in -PidFile (many_nodes.py measure writes it), so the Nuke process measured is the one killed, whatever launched it.
# Columns: epoch ms, dedicated and shared GPU memory of the process in bytes (GPU Process Memory counters, summed over adapters), private bytes, working set, the machine's available memory in MB, and the whole GPU's used MiB from nvidia-smi.
# Limits: the process's dedicated GPU memory above -MaxDedicatedGB, or the machine's available memory below -MinFreeGB, kills the process by its id and writes the reason to -Killed.
param(
    [Parameter(Mandatory = $true)][string]$PidFile,
    [Parameter(Mandatory = $true)][string]$Out,
    [Parameter(Mandatory = $true)][string]$Stop,
    [Parameter(Mandatory = $true)][string]$Killed,
    [double]$MaxDedicatedGB = 11,
    [double]$MinFreeGB = 8,
    [int]$IntervalMs = 500
)

while (-not (Test-Path $PidFile)) {
    if (Test-Path $Stop) { exit 0 }
    Start-Sleep -Milliseconds 200
}
$procId = [int]((Get-Content $PidFile -Raw).Trim())
$smi = Get-Command nvidia-smi -ErrorAction SilentlyContinue
"t_ms,dedicated_bytes,shared_bytes,private_bytes,working_set_bytes,available_mb,gpu_used_mib" | Set-Content -Encoding ascii $Out
$counters = @("\GPU Process Memory(pid_${procId}_*)\Dedicated Usage", "\GPU Process Memory(pid_${procId}_*)\Shared Usage", "\Memory\Available MBytes")
while (-not (Test-Path $Stop)) {
    $t = [DateTimeOffset]::Now.ToUnixTimeMilliseconds()
    $dedicated = 0.0
    $shared = 0.0
    $available = -1.0
    try {
        $s = Get-Counter -Counter $counters -ErrorAction SilentlyContinue
        foreach ($c in $s.CounterSamples) {
            if ($c.Path -like '*dedicated usage') { $dedicated += $c.CookedValue }
            elseif ($c.Path -like '*shared usage') { $shared += $c.CookedValue }
            elseif ($c.Path -like '*available mbytes') { $available = $c.CookedValue }
        }
    } catch {}
    if ($available -lt 0) {
        $available = [double](Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory / 1024
    }
    $p = Get-Process -Id $procId -ErrorAction SilentlyContinue
    if (-not $p) { break }
    $used = ""
    if ($smi) {
        $line = & $smi.Source --query-gpu=memory.used --format=csv,noheader,nounits | Select-Object -First 1
        if ($line) { $used = $line.Trim() }
    }
    "$t,$([int64]$dedicated),$([int64]$shared),$($p.PrivateMemorySize64),$($p.WorkingSet64),$([int64]$available),$used" | Add-Content -Encoding ascii $Out
    $reason = ""
    if ($dedicated -gt $MaxDedicatedGB * 1GB) { $reason = "dedicated GPU memory $([math]::Round($dedicated / 1GB, 2)) GB above $MaxDedicatedGB GB" }
    elseif ($available -ge 0 -and $available -lt $MinFreeGB * 1024) { $reason = "available memory $([math]::Round($available / 1024, 2)) GB below $MinFreeGB GB" }
    if ($reason) {
        Stop-Process -Id $procId -Force -ErrorAction SilentlyContinue
        "$t $reason" | Set-Content -Encoding ascii $Killed
        break
    }
    Start-Sleep -Milliseconds $IntervalMs
}
