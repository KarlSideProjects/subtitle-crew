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
    foreach ($name in 'python','tesseract','ffmpeg','vc14_runtime','whisper.cpp','llvm-openmp') {
        if (!($lock -match ('/' + [regex]::Escape($name) + '-[0-9]'))) { throw "缺少 $name" }
    }
    $null = [scriptblock]::Create((Get-Content "$PSScriptRoot/Install.ps1" -Raw))
    $stage = New-Item -ItemType Directory -Path "target/$([guid]::NewGuid())"
    try {
        New-Item -ItemType Directory -Path "$stage/scripts" | Out-Null
        Copy-Item $binary, 'assets/logo.ico', 'LICENSE', "$PSScriptRoot/Install.cmd", "$PSScriptRoot/Install.ps1", "$PSScriptRoot/runtime.lock" -Destination $stage
        Copy-Item scripts/screen_cards.py -Destination "$stage/scripts"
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
