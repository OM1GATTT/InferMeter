$ErrorActionPreference = 'Stop'
$kitRoot = Split-Path -Parent $PSScriptRoot
$repo = 'KVMem/Bonsai2.5-27B-T5-MTP-Q4-NInfer'
$file = 'Bonsai2.5-T5-MTP-Q4.ninfer'
$sha256 = '58ad648caeb49320f8ec85dcf420b9c5aaa1364d3c71ca97f50e2253ea043319'
$directory = Join-Path $kitRoot 'models'
$model = Join-Path $directory $file
$runtimeDirectory = Join-Path $kitRoot 'runtime'
$runtimeName = 'kvmem-v0.19.1-windows-x64-nvidia-50-unified'
$archive = Join-Path $runtimeDirectory "$runtimeName.zip"
$runtimeSha256 = '822b18bd904e3b04a015c56cc0ca4aaef04499e3e801548dd9cd9e2656528854'

try {
    New-Item -ItemType Directory -Force -Path $directory | Out-Null
    New-Item -ItemType Directory -Force -Path $runtimeDirectory | Out-Null
    $lock = [IO.File]::Open((Join-Path $directory 'download.lock'), 'OpenOrCreate', 'ReadWrite', 'None')
    try {
        $files = @($file, 'LICENSE', 'NOTICE', 'SHA256SUMS', 'provenance.json')
        $missing = @($files | Where-Object { -not (Test-Path -LiteralPath (Join-Path $directory $_) -PathType Leaf) })
        if ($missing.Count) {
            $client = Get-Command modelscope.exe -ErrorAction Stop
            & $client.Source download $repo @missing --local-dir $directory
            if ($LASTEXITCODE -ne 0) { throw "ModelScope download failed (exit $LASTEXITCODE). Rerun to resume." }
        }
        Write-Host "Checking SHA-256 for $file ..."
        if ((Get-FileHash -LiteralPath $model -Algorithm SHA256).Hash -ne $sha256) {
            throw "SHA-256 mismatch. Move the invalid file out of models and rerun: $model"
        }
        Write-Host "Model ready: $model"

        $worker = Join-Path $runtimeDirectory "$runtimeName/workers/ninfer/ninfer-kvmem-server.exe"
        $cuda = Join-Path $runtimeDirectory "$runtimeName/runtime/cuda/cublasLt64_13.dll"
        $ready = Join-Path $runtimeDirectory "$runtimeName/.installed"
        if (-not ((Test-Path $ready) -and (Test-Path $worker) -and (Test-Path $cuda))) {
            if (-not (Test-Path -LiteralPath $archive) -or (Get-Item -LiteralPath $archive).Length -lt 1069379363) {
                $url = "https://github.com/kvmem/kvmem/releases/download/v0.19.1/$runtimeName.zip"
                & curl.exe --fail --location --retry 2 --continue-at - --output $archive $url
                if ($LASTEXITCODE -ne 0) { throw "KVMem download failed (exit $LASTEXITCODE). Rerun to resume." }
            }
            Write-Host 'Checking KVMem archive SHA-256 ...'
            if ((Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -ne $runtimeSha256) {
                throw "KVMem archive SHA-256 mismatch. Move the invalid archive out of runtime and rerun: $archive"
            }
            & tar.exe -xf $archive -C $runtimeDirectory
            if ($LASTEXITCODE -ne 0 -or -not (Test-Path $worker) -or -not (Test-Path $cuda)) {
                throw 'KVMem extraction failed. Close any running worker and rerun.'
            }
            New-Item -ItemType File -Force -Path $ready | Out-Null
        }
        Write-Host "NInfer runtime ready: $worker"
    } finally {
        $lock.Dispose()
    }
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
}
