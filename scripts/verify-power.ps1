# NOVA HUB — laboratorio de continuidad ante suspensión, hibernación y apagado de Windows (QR-S).
#
# Se ejecuta en DOS fases con un cambio de energía real entre medias. Usa nova-testgame (nunca un
# juego real) y la misma regla de identidad que NOVA Agent: PID + hora de creación.
#
#   1. Preparar:  powershell -ExecutionPolicy Bypass -File scripts\verify-power.ps1 -Phase prepare -Scenario hibernate
#   2. Cambiar el estado de energía (a mano, o con -Trigger en la fase prepare).
#   3. Verificar: powershell -ExecutionPolicy Bypass -File scripts\verify-power.ps1 -Phase verify -Scenario hibernate
#
# Escenarios y resultado esperado:
#   sleep      Suspensión (S3 / Modern Standby S0ix) .......... conservado
#   hibernate  Hibernación (S4) ............................... conservado
#   shutdown   Apagar con Inicio rápido (cierra la sesión) .... perdido
#   full       Apagado completo (shutdown /s) ................. perdido
#   restart    Reiniciar ...................................... perdido
#
# -Trigger lanza el cambio al terminar la preparación (pide confirmación):
#   sleep → rundll32 powrprof.dll,SetSuspendState 0,1,0 (con la hibernación activada, Windows
#           puede hibernar en su lugar: en ese caso el resultado sigue siendo «conservado»)
#   hibernate → shutdown /h · shutdown → shutdown /s /hybrid /t 0 · full → shutdown /s /t 0
#   restart → shutdown /r /t 0
#
# Informe en scripts\verify-power.log. Requiere compilar antes: cargo build -p nova-qr-lab

param(
    [Parameter(Mandatory = $true)][ValidateSet('prepare', 'verify')][string]$Phase,
    [Parameter(Mandatory = $true)][ValidateSet('sleep', 'hibernate', 'shutdown', 'full', 'restart')][string]$Scenario,
    [switch]$Trigger,
    [string]$BuildProfile = 'debug'
)

$ErrorActionPreference = 'Continue'
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$root = Split-Path -Parent $PSScriptRoot
$log = Join-Path $PSScriptRoot 'verify-power.log'
function Log([string]$s) { Write-Host $s; Add-Content -Path $log -Value $s -Encoding UTF8 }

$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
$lab = Join-Path $target "$BuildProfile\nova-qr-lab.exe"
if (-not (Test-Path $lab)) { Log "[FALLO] No existe $lab. Compila con: cargo build -p nova-qr-lab"; exit 2 }
$stateDir = Join-Path $env:LOCALAPPDATA 'NOVA\lab'
New-Item -ItemType Directory -Force -Path $stateDir | Out-Null
$state = Join-Path $stateDir "power-$Scenario.json"
$expect = if ($Scenario -in @('sleep', 'hibernate')) { 'preserved' } else { 'lost' }

Log ("`n=== {0} · {1} · {2} ===" -f (Get-Date -Format s), $Scenario, $Phase)
$hib = (Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\Power' -Name HibernateEnabled -ErrorAction SilentlyContinue).HibernateEnabled
$fast = (Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager\Power' -Name HiberbootEnabled -ErrorAction SilentlyContinue).HiberbootEnabled
Log "Hibernación: $hib · Inicio rápido: $fast"
$boot = (Get-CimInstance Win32_OperatingSystem).LastBootUpTime
Log "Último arranque según Windows: $boot"
if ($Scenario -eq 'hibernate' -and $hib -ne 1) { Log '[AVISO] La hibernación está desactivada (powercfg /hibernate on para activarla).' }
if ($Scenario -eq 'shutdown' -and $fast -ne 1) { Log '[AVISO] Inicio rápido está desactivado: «shutdown» se comporta como un apagado completo.' }

if ($Phase -eq 'prepare') {
    & $lab power prepare $state 2>&1 | ForEach-Object { Log $_ }
    $code = $LASTEXITCODE
    if ($code -ne 0) { Log "[FALLO] La preparación falló (código $code)."; exit $code }
    Log "Preparado. Resultado esperado tras '$Scenario': $expect."
    Log "Al volver: powershell -ExecutionPolicy Bypass -File scripts\verify-power.ps1 -Phase verify -Scenario $Scenario"
    if ($Trigger) {
        $cmd = switch ($Scenario) {
            'sleep' { 'rundll32.exe powrprof.dll,SetSuspendState 0,1,0' }
            'hibernate' { 'shutdown /h' }
            'shutdown' { 'shutdown /s /hybrid /t 0' }
            'full' { 'shutdown /s /t 0' }
            'restart' { 'shutdown /r /t 0' }
        }
        $ok = Read-Host "Se ejecutará '$cmd'. Guarda tu trabajo. ¿Continuar? (s/N)"
        if ($ok -eq 's') { Log "Ejecutando: $cmd"; cmd /c $cmd } else { Log 'Cambio de energía cancelado; hazlo a mano.' }
    }
    exit 0
}

& $lab power verify $state --expect $expect 2>&1 | ForEach-Object { Log $_ }
$code = $LASTEXITCODE
Log $(if ($code -eq 0) { "[OK]    Escenario ${Scenario}: resultado $expect, como se esperaba." } else { "[FALLO] Escenario $Scenario (código $code). Revisa el detalle arriba." })
Log 'Diario de NOVA Agent (si estaba en ejecución): Ajustes → Energía y continuidad → Diario de energía.'
exit $code
