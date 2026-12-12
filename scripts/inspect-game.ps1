# NOVA HUB — revisa un juego YA ABIERTO con las reglas de Quick Resume, en modo de solo lectura.
# No lo suspende ni pide permisos de suspensión: seguro para juegos con anticheat.
#
# Uso (desde la carpeta nova-hub, con el juego abierto):
#   powershell -ExecutionPolicy Bypass -File scripts\inspect-game.ps1 -Name fortnite
# Informe: scripts\inspect-game.log

param([string]$Name = 'fortnite')

$ErrorActionPreference = 'Continue'
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$root = Split-Path -Parent $PSScriptRoot
$log = Join-Path $PSScriptRoot 'inspect-game.log'
Remove-Item $log -ErrorAction SilentlyContinue
function Log([string]$s) { Write-Host $s; Add-Content -Path $log -Value $s -Encoding UTF8 }

Set-Location $root
Log "NOVA — revisión de un juego abierto («$Name») · $(Get-Date -Format s)"
cargo build -p nova-qr-lab 2>&1 | Where-Object { $_ -match 'error|Finished' } | ForEach-Object { Log "$_" }
$targetDir = (cargo metadata --format-version 1 --no-deps | ConvertFrom-Json).target_directory
$lab = Join-Path $targetDir 'debug\nova-qr-lab.exe'
$out = Join-Path $env:TEMP 'nova-inspect.out'
$p = Start-Process -FilePath $lab -ArgumentList @('inspect', $Name) -NoNewWindow -PassThru -RedirectStandardOutput $out -RedirectStandardError "$out.err"
$null = $p.Handle
[void]$p.WaitForExit(60000)
Get-Content $out, "$out.err" -Encoding UTF8 -ErrorAction SilentlyContinue | ForEach-Object { Log "$_" }
Remove-Item $out, "$out.err" -ErrorAction SilentlyContinue
Log "Informe: $log"
