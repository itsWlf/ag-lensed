# Removes Lensed for Autograph: the effect and the panel that plugins/ag/install.ps1 installed (only folders it installed).
# Usage: powershell -ExecutionPolicy Bypass -File plugins/ag/uninstall.ps1 [-OfxDir <folder>] [-PythonDir <folder>] [-EffectOnly | -PanelOnly] [-Force]
param([string]$OfxDir = '', [string]$PythonDir = '', [switch]$EffectOnly, [switch]$PanelOnly, [switch]$Force)
$forward = @{ Uninstall = $true }
foreach ($k in 'OfxDir', 'PythonDir') { if ($PSBoundParameters[$k]) { $forward[$k] = $PSBoundParameters[$k] } }
foreach ($k in 'EffectOnly', 'PanelOnly', 'Force') { if ($PSBoundParameters[$k]) { $forward[$k] = $true } }
& (Join-Path $PSScriptRoot 'install.ps1') @forward
exit $LASTEXITCODE
