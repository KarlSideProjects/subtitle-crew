#requires -Version 5.1
param([switch]$CrossBuilt)
$ErrorActionPreference = 'Stop'
Push-Location "$PSScriptRoot/../.."
try {
    $target = 'x86_64-pc-windows-msvc'
    if (!$CrossBuilt) {
        & cargo build --locked --release --target $target --bin subtitle-crew
        if ($LASTEXITCODE) { throw 'Windows 編譯失敗' }
    }
    $binary = "target/$target/release/subtitle-crew.exe"
    $bytes = [IO.File]::ReadAllBytes((Resolve-Path $binary).Path)
    $pe = [BitConverter]::ToInt32($bytes, 60)
    if ([BitConverter]::ToUInt32($bytes,$pe) -ne 0x4550 -or
        [BitConverter]::ToUInt16($bytes,($pe+4)) -ne 0x8664 -or
        [BitConverter]::ToUInt16($bytes,($pe+92)) -ne 2) {
        throw '主程式必須是 Windows x64 GUI 執行檔。'
    }
    $lock = Get-Content "$PSScriptRoot/runtime.lock"
    if ($lock[0] -ne '@EXPLICIT' -or ($lock | Select-Object -Skip 1 | Where-Object {
        $_ -cnotmatch '^https://conda\.anaconda\.org/conda-forge/(win-64|noarch)/(?:[\w.+-]|%21)+#[a-f0-9]{64}$'
    })) { throw '依賴清單包含未驗證的來源或雜湊。' }
    foreach ($name in 'python','tesseract','ffmpeg','vc14_runtime','pip') {
        if (!($lock -match ('/' + [regex]::Escape($name) + '-[0-9]'))) { throw "缺少 $name" }
    }
    $wheels = Get-Content "$PSScriptRoot/asr-wheels.lock" | Where-Object { $_ -notmatch '^#' }
    if (!$wheels -or ($wheels | Where-Object {
        $_ -cnotmatch '^https://(?:files\.pythonhosted\.org/packages/[a-f0-9/]+/[\w.%-]+|download-r2\.pytorch\.org/whl/cpu/(?:torch|torchaudio)-[0-9.]+%2Bcpu-cp313-cp313-win_amd64)\.whl#sha256=[a-f0-9]{64}$'
    })) { throw '語音辨識依賴包含未驗證的來源或雜湊。' }
    foreach ($name in 'torch','torchaudio','numpy','transformers') {
        if (!($wheels -match "/$name-[0-9]")) { throw "語音辨識缺少 $name" }
    }
    $cudaLocks = foreach ($cuda in 'cu126','cu128') {
        $path = "$PSScriptRoot/asr-$cuda.lock"
        $pinned = @(Get-Content $path | Where-Object { $_ -notmatch '^#' })
        foreach ($name in 'torch','torchaudio') {
            if ($pinned.Count -ne 2 -or !($pinned -cmatch "^https://download-r2\.pytorch\.org/whl/$cuda/${name}-2\.10\.0%2B$cuda-cp313-cp313-win_amd64\.whl#sha256=[a-f0-9]{64}$")) {
                throw "CUDA 語音辨識依賴 $cuda/$name 的來源或雜湊無效。"
            }
        }
        $path
    }
    $amdLock = "$PSScriptRoot/asr-amd.lock"
    $amdPackages = @(Get-Content $amdLock | Where-Object { $_ -notmatch '^#' })
    foreach ($pattern in @(
        'rocm-7\.2\.1\.tar\.gz'
        'rocm_sdk_core-7\.2\.1-py3-none-win_amd64\.whl'
        'rocm_sdk_devel-7\.2\.1-py3-none-win_amd64\.whl'
        'rocm_sdk_libraries_custom-7\.2\.1-py3-none-win_amd64\.whl'
        'torch-2\.9\.1%2Brocm7\.2\.1-cp312-cp312-win_amd64\.whl'
        'torchaudio-2\.9\.1%2Brocm7\.2\.1-cp312-cp312-win_amd64\.whl'
    )) {
        if (!($amdPackages -cmatch "^https://repo\.radeon\.com/rocm/windows/rocm-rel-7\.2\.1/$pattern#sha256=[a-f0-9]{64}$")) {
            throw 'AMD ROCm 清單缺少已驗證的官方套件。'
        }
    }
    if ($amdPackages | Where-Object {
        $_ -cnotmatch '^https://(?:repo\.radeon\.com/rocm/windows/rocm-rel-7\.2\.1/[\w.%+-]+\.(?:whl|tar\.gz)|files\.pythonhosted\.org/packages/[a-f0-9/]+/[\w.%-]+-cp312-cp312-win_amd64\.whl)#sha256=[a-f0-9]{64}$'
    }) { throw 'AMD ROCm 清單包含未驗證的來源或雜湊。' }
    $null = [scriptblock]::Create((Get-Content "$PSScriptRoot/Install.ps1" -Raw))
    $null = [scriptblock]::Create((Get-Content "$PSScriptRoot/InstallAmd.ps1" -Raw))
    $stage = New-Item -ItemType Directory -Path "target/$([guid]::NewGuid())"
    try {
        New-Item -ItemType Directory -Path "$stage/scripts" | Out-Null
        Copy-Item $binary, 'assets/logo.ico', 'LICENSE', "$PSScriptRoot/Install.cmd", "$PSScriptRoot/Install.ps1", "$PSScriptRoot/runtime.lock", "$PSScriptRoot/asr-wheels.lock" -Destination $stage
        Copy-Item ($cudaLocks + $amdLock + "$PSScriptRoot/InstallAmd.ps1") -Destination $stage
        Copy-Item scripts/screen_cards.py, scripts/cohere_asr.py, scripts/cohere_infer.py, scripts/cohere-model.json -Destination "$stage/scripts"
        $zip = Join-Path (Resolve-Path target) 'SubtitleCrew-Windows-x64.zip'
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        [IO.Compression.ZipFile]::CreateFromDirectory($stage.FullName, "$stage.zip")
        Move-Item "$stage.zip" $zip -Force
        $hash = (Get-FileHash $zip).Hash
        "$hash  SubtitleCrew-Windows-x64.zip" | Set-Content "$zip.sha256" -Encoding ascii
        Write-Host "$zip  $hash"
    } finally {
        Remove-Item -LiteralPath $stage.FullName -Force -Recurse
    }
} finally { Pop-Location }
