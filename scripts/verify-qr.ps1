# NOVA HUB — verificación de Quick Resume (Fase 3) en Windows, con procesos REALES.
#
#   1. Pruebas automáticas de todo el workspace (cargo test).
#   2. nova-qr-lab qr1     → suspensión/reanudación transaccional con NtSuspendProcess.
#   2b. nova-qr-lab focus  → ventana correcta, restaurada y primer plano comprobado.
#   2c. nova-qr-lab hide   → suspendido = fuera de Alt+Tab y de la barra de tareas; reanudado = de vuelta.
#   3. nova-qr-lab engine  → motor de sesiones completo (cambiar, volver, límite, sesión perdida).
#   4. nova-qr-lab agent   → NOVA Agent real: atajo del Switcher registrado, memoria, VRAM.
#   5. (opcional) QR-E con RetroArch: -RetroArch <retroarch.exe> -Core <núcleo.dll> -Rom <juego>
#
# Uso (desde la carpeta nova-hub):
#   powershell -ExecutionPolicy Bypass -File scripts\verify-qr.ps1
#   ... -Hotkey 'Ctrl+Alt+G'   # cambia y guarda el atajo del Switcher si el de fábrica está ocupado
# Deja el informe en scripts\verify-qr.log. No toca juegos reales: usa nova-testgame.

param(
    [string]$RetroArch = '',
    [string]$Core = '',
    [string]$Rom = '',
    [string]$Hotkey = ''   # p. ej. 'Ctrl+Alt+G' si Ctrl+Alt+Espacio está ocupado
)

$ErrorActionPreference = 'Continue'
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8   # el laboratorio escribe UTF-8
$root = Split-Path -Parent $PSScriptRoot
$log = Join-Path $PSScriptRoot 'verify-qr.log'
Remove-Item $log -ErrorAction SilentlyContinue
$summary = New-Object System.Collections.ArrayList

function Log([string]$s) { Write-Host $s; Add-Content -Path $log -Value $s -Encoding UTF8 }
function Step([string]$name, [int]$code) {
    $ok = ($code -eq 0)
    [void]$summary.Add([pscustomobject]@{ Paso = $name; OK = $ok })
    Log ("{0} {1} (código {2})" -f ($(if ($ok) { '[OK]   ' } else { '[FALLO]' })), $name, $code)
}

# Ejecuta el laboratorio con la salida en un archivo y un tiempo máximo: si algo quedara
# colgado, la verificación sigue y lo informa en vez de quedarse esperando.
function RunLab([string]$exe, [string[]]$labArgs, [int]$timeoutSec = 300) {
    $out = Join-Path $env:TEMP ("nova-lab-{0}.out" -f [guid]::NewGuid())
    $err = "$out.err"
    $quoted = $labArgs | ForEach-Object { if ($_ -match '\s') { '"' + $_ + '"' } else { $_ } }
    $p = Start-Process -FilePath $exe -ArgumentList $quoted -NoNewWindow -PassThru -RedirectStandardOutput $out -RedirectStandardError $err
    $null = $p.Handle   # sin esto PowerShell no conserva el código de salida
    $finished = $p.WaitForExit($timeoutSec * 1000)
    if (-not $finished) {
        Log "[FALLO] El laboratorio superó $timeoutSec s; se detiene."
        Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
    }
    Get-Content -Path $out -Encoding UTF8 -ErrorAction SilentlyContinue | ForEach-Object { Log "$_" }
    Get-Content -Path $err -Encoding UTF8 -ErrorAction SilentlyContinue | ForEach-Object { Log "$_" }
    Remove-Item $out, $err -ErrorAction SilentlyContinue
    if (-not $finished) { return 124 }
    $p.WaitForExit()
    if ($null -eq $p.ExitCode) { return 125 }
    return [int]$p.ExitCode
}

Set-Location $root
Log "NOVA — verificación de Quick Resume · $(Get-Date -Format s)"
Log "Windows: $([System.Environment]::OSVersion.VersionString) · rustc: $(rustc --version 2>&1)"
$gpu = (Get-CimInstance Win32_VideoController -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Name) -join ', '
$ram = [math]::Round((Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory / 1GB, 1)
Log "GPU: $gpu · RAM: $ram GB"
Log ''

# 0. Restos de una ejecución anterior: procesos de prueba (bloquearían la recompilación).
Get-Process nova-testgame, nova-qr-lab, LabAlpha, LabBeta -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue

# Un agente anterior (compilación vieja) se cierra si no tiene sesiones vivas.
$sd = node "$PSScriptRoot\shutdown-agent.mjs" 2>&1
Log "Agente previo: $sd"
Start-Sleep -Milliseconds 800

# 1. Pruebas automáticas
Log ''
Log '== cargo test --workspace =='
cargo test --workspace 2>&1 | Where-Object { $_ -match 'test result|FAILED|panicked|error(\[|:)' } | ForEach-Object { Log "$_" }
Step 'Pruebas automáticas (cargo test)' $LASTEXITCODE

# 2. Compilación del laboratorio y del agente
Log ''
Log '== cargo build -p nova-qr-lab -p nova-agent =='
cargo build -p nova-qr-lab -p nova-agent 2>&1 | Where-Object { $_ -match 'error|warning: unused|Finished' } | ForEach-Object { Log "$_" }
Step 'Compilación' $LASTEXITCODE
if ($LASTEXITCODE -ne 0) { Log 'Se detiene: la compilación falló.'; exit 1 }
$targetDir = (cargo metadata --format-version 1 --no-deps | ConvertFrom-Json).target_directory
$lab = Join-Path $targetDir 'debug\nova-qr-lab.exe'
$agentExe = Join-Path $targetDir 'debug\nova-agent.exe'

# 3. QR-1 con procesos controlados
Log ''
Log '== nova-qr-lab qr1 =='
$code = RunLab $lab @('qr1')
Step 'QR-1: suspensión y reanudación (nova-testgame)' $code

# 3b. Ventana y primer plano tras reanudar (ventanas reales de nova-testgame)
Log ''
Log '== nova-qr-lab focus =='
$code = RunLab $lab @('focus')
Step 'Ventana: localizar, restaurar y comprobar el primer plano' $code

Log ''
Log '== nova-qr-lab hide =='
$code = RunLab $lab @('hide')
Step 'Ocultar de Alt+Tab y barra de tareas mientras está suspendido' $code

# 4. Motor de sesiones completo
Log ''
Log '== nova-qr-lab engine =='
$code = RunLab $lab @('engine')
Step 'Motor de sesiones: cambiar, volver, límite, sesión perdida' $code

# 5. Agente real: atajo global y métricas
Log ''
Log '== NOVA Agent: atajo y métricas =='
$agent = Start-Process -FilePath $agentExe -WorkingDirectory $root -PassThru -WindowStyle Hidden
Start-Sleep -Seconds 3
Log "nova-agent PID $($agent.Id)"
$agentArgs = @('agent'); if ($Hotkey) { $agentArgs += $Hotkey }
$code = RunLab $lab $agentArgs 60
Step 'Agente: atajo del Switcher registrado y memoria medida' $code

# 6. QR-E (opcional)
if ($RetroArch -and $Core -and $Rom) {
    Log ''
    Log '== nova-qr-lab qre =='
    $code = RunLab $lab @('qre', $RetroArch, $Core, $Rom)
    Step 'QR-E: RetroArch guardar, cerrar, restaurar' $code
} else {
    Log ''
    Log 'QR-E con RetroArch: omitido (no se indicaron -RetroArch, -Core y -Rom).'
}

# Limpieza: ningún proceso de prueba debe quedar vivo (tampoco suspendido).
Get-Process nova-testgame, LabAlpha, LabBeta -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue

Log ''
Log '== Resumen =='
$summary | ForEach-Object { Log ("{0} {1}" -f ($(if ($_.OK) { '[OK]   ' } else { '[FALLO]' })), $_.Paso) }
$failed = @($summary | Where-Object { -not $_.OK }).Count
Log ("{0} pasos correctos, {1} con fallos. Informe: {2}" -f ($summary.Count - $failed), $failed, $log)
Log 'El agente iniciado aquí se cierra solo a los 30 s sin clientes ni sesiones.'
