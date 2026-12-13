# Builds the After Effects plugin and writes its folder: lensed.aex with the kernels and the lens library under Resources.
# Usage: plugins/ae/build.ps1 [-Out <folder>]; the folder defaults to plugins/ae/build/lensed.
param(
    [string]$Out = ""
)
# Failures stop the script through the exit code of cargo and -ErrorAction on each file step.
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$repo = Resolve-Path (Join-Path $here "..\..")
if ($Out -eq "") { $Out = Join-Path $here "build\lensed" }

Push-Location $here
try {
    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
} finally {
    Pop-Location
}

New-Item -ItemType Directory -Force $Out -ErrorAction Stop | Out-Null
$resources = Join-Path $Out "Resources"
if (Test-Path $resources) { Remove-Item -Recurse -Force $resources -ErrorAction Stop }
New-Item -ItemType Directory -Force (Join-Path $resources "kernels") -ErrorAction Stop | Out-Null
New-Item -ItemType Directory -Force (Join-Path $resources "lenses") -ErrorAction Stop | Out-Null
Copy-Item -Force (Join-Path $here "target\release\lensed_ae.dll") (Join-Path $Out "lensed.aex") -ErrorAction Stop
Copy-Item -Recurse -Force (Join-Path $repo "kernels\*") (Join-Path $resources "kernels") -ErrorAction Stop
# The lens library of the repository alone: the lens files git tracks, without a working copy's linked collection folders.
Push-Location $repo
try {
    $tracked = git ls-files lenses
    if ($LASTEXITCODE -ne 0) { throw "git ls-files failed" }
} finally {
    Pop-Location
}
foreach ($rel in $tracked) {
    $to = Join-Path $resources ($rel -replace '^lenses/', 'lenses\' -replace '/', '\')
    New-Item -ItemType Directory -Force (Split-Path -Parent $to) -ErrorAction Stop | Out-Null
    Copy-Item -Force (Join-Path $repo ($rel -replace '/', '\')) $to -ErrorAction Stop
}
Write-Output "wrote $Out"
