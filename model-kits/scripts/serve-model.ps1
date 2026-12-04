param(
    [Parameter(Mandatory)][ValidateSet('Start', 'Stop')][string]$Action,
    [ValidateRange(1, 65535)][int]$Port = 8091,
    [ValidateRange(0, 63)][int]$Gpu = 0,
    [ValidateRange(6144, 262144)][int]$Context = 262144,
    [ValidateSet(256, 512, 1024, 2048, 4096)][int]$Prefill,
    [ValidateRange(0, 15)][int]$Drafts = 2,
    [switch]$Vision
)

$ErrorActionPreference = 'Stop'
$kitRoot = Split-Path -Parent $PSScriptRoot
$modelId = 'bonsai2.5-27b'
$runtime = Join-Path $kitRoot 'runtime/kvmem-v0.19.1-windows-x64-nvidia-50-unified'
$worker = [IO.Path]::GetFullPath((Join-Path $runtime 'workers/ninfer/ninfer-kvmem-server.exe'))
$model = [IO.Path]::GetFullPath((Join-Path $kitRoot 'models/Bonsai2.5-T5-MTP-Q4.ninfer'))
$state = Join-Path $kitRoot 'state'
$instance = Join-Path $state 'server.json'
$stdout = Join-Path $state 'server.stdout.log'
$stderr = Join-Path $state 'server.stderr.log'

function Get-ManagedServer {
    if (-not (Test-Path -LiteralPath $instance)) { return }
    $saved = Get-Content -LiteralPath $instance -Raw | ConvertFrom-Json
    $process = Get-Process -Id $saved.pid -ErrorAction SilentlyContinue
    if (-not $process -or $process.Path -ne $worker) { return }
    $null = $process.Handle
    if ($process.StartTime.ToUniversalTime().Ticks.ToString() -eq $saved.started) {
        $process
    }
}

try {
    New-Item -ItemType Directory -Force -Path $state | Out-Null
    $lock = [IO.File]::Open((Join-Path $state 'server.lock'), 'OpenOrCreate', 'ReadWrite', 'None')
    try {
        $active = Get-ManagedServer
        if ($Action -eq 'Stop') {
            if ($active -and -not $active.HasExited) {
                Stop-Process -InputObject $active
                if (-not $active.WaitForExit(10000)) { throw "Server PID $($active.Id) did not exit." }
                Write-Host "Stopped NInfer PID $($active.Id)."
            } else {
                Write-Host 'No managed NInfer server is running.'
            }
            if (Test-Path -LiteralPath $instance) { Remove-Item -LiteralPath $instance }
            return
        }

        if ($active -and -not $active.HasExited) { throw "NInfer PID $($active.Id) is already running. Use stop-model.bat first." }
        if (-not (Test-Path -LiteralPath $worker -PathType Leaf)) { throw 'NInfer runtime missing. Run download-model.bat first.' }
        if (-not (Test-Path -LiteralPath $model -PathType Leaf) -or (Get-Item -LiteralPath $model).Length -ne 6478191616) {
            throw 'Model missing or incomplete. Run download-model.bat first.'
        }
        $listeners = [Net.NetworkInformation.IPGlobalProperties]::GetIPGlobalProperties().GetActiveTcpListeners()
        if ($Port -in $listeners.Port) { throw "TCP port $Port is already in use. Choose another with -Port." }

        $smi = Get-Command nvidia-smi.exe -ErrorAction Stop
        $gpuInfo = & $smi.Source -i $Gpu --query-gpu=uuid,name,compute_cap,memory.free --format=csv,noheader,nounits
        if ($LASTEXITCODE -ne 0) { throw "Could not query NVIDIA GPU $Gpu." }
        $uuid, $name, $capability, $memory = $gpuInfo -split ',\s*'
        if ($capability -ne '12.0') { throw "The bundled SM120a runtime requires an RTX 50-series GPU. Found $name ($capability)." }
        $freeMiB = [int]$memory
        if (-not $Prefill) {
            $Prefill = if ($freeMiB -ge 8704) { 1024 } else { 256 }
        }

        $env:CUDA_VISIBLE_DEVICES = $uuid
        $env:PATH = "$(Join-Path $runtime 'runtime/cuda');$env:PATH"
        Remove-Item Env:MODELSCOPE_API_TOKEN -ErrorAction SilentlyContinue
        $arguments = @(
            ('"{0}"' -f $model), '--model-id', $modelId, '--host', '127.0.0.1', '--port', $Port,
            '--device', 0, '--device-profile', 'off', '--max-context', $Context, '--kv-capacity', $Context,
            '--kv-dtype', 'rk4v4', '--gdn-state-fp16', '--host-cache-mib', 0, '--cuda-graph-allowance-mib', 128,
            '--prefill-chunk', $Prefill, '--max-concurrency', 1, '--default-max-tokens', 2048, '--no-thinking',
            '--ngram-draft-tokens', 0, '--log-colours', 'off'
        )
        if ($Drafts) { $arguments += '--spec', 'mtp', '--draft-tokens', $Drafts }
        else { $arguments += '--spec', 'none' }
        if ($Vision) { $arguments += '--vision', '--vision-residency', 'overlay', '--vision-max-merged', 1024 }

        Write-Host "$name ($freeMiB MiB free) | context/KV $Context | prefill $Prefill | MTP $Drafts | vision $Vision"
        $server = Start-Process -FilePath $worker -ArgumentList $arguments -WorkingDirectory (Split-Path $worker) `
            -WindowStyle Hidden -RedirectStandardOutput $stdout -RedirectStandardError $stderr -PassThru
        try {
            @{ pid = $server.Id; started = $server.StartTime.ToUniversalTime().Ticks.ToString() } |
                ConvertTo-Json -Compress | Set-Content -LiteralPath $instance -Encoding ASCII
        } catch {
            if (-not $server.HasExited) { Stop-Process -InputObject $server -ErrorAction SilentlyContinue }
            throw
        }
    } finally {
        $lock.Dispose()
    }

    $baseUrl = "http://127.0.0.1:$Port"
    $deadline = [DateTime]::UtcNow.AddSeconds(120)
    while ([DateTime]::UtcNow -lt $deadline -and -not $server.HasExited) {
        $models = $null
        try { $models = Invoke-RestMethod -Uri "$baseUrl/v1/models" -TimeoutSec 2 } catch { }
        if ($modelId -in $models.data.id -and -not $server.HasExited) {
            Write-Host "NInfer ready (PID $($server.Id)): $baseUrl/v1"
            Write-Host "Model: $modelId | Metrics: $baseUrl/metrics | Logs: $state"
            return
        }
        Start-Sleep -Milliseconds 500
    }
    if ($server.HasExited) { throw "NInfer exited with code $($server.ExitCode). See $stderr and $stdout" }
    throw "NInfer is still starting (PID $($server.Id)). See $stderr or run stop-model.bat."
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
}
