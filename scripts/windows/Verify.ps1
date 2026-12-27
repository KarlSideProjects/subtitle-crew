#requires -Version 5.1
param([switch]$SkipWindow, [switch]$FullAmd)
$ErrorActionPreference = 'Stop'
$zip = (Resolve-Path "$PSScriptRoot/../../target/SubtitleCrew-Windows-x64.zip").Path
if ((Get-FileHash $zip).Hash -ne ((Get-Content "$zip.sha256") -split ' ')[0]) {
    throw '安裝包雜湊不符。'
}
$test = New-Item -ItemType Directory -Path (Join-Path $env:TEMP "字幕 測試-$([guid]::NewGuid())")
$oldPath = $env:PATH
$oldTess = $env:TESSDATA_PREFIX
$previous = $env:LOCALAPPDATA
try {
    $env:LOCALAPPDATA = $test.FullName
    Expand-Archive -LiteralPath $zip -DestinationPath "$test/package"
    $installer = "$test/package/Install.ps1"
    $installerText = Get-Content -LiteralPath $installer -Raw
    $amdHelper = "$test/package/InstallAmd.ps1"
    . $amdHelper
    $gpu = [PSCustomObject]@{
        Name = 'AMD Radeon RX 9070 XT'
        PNPDeviceID = 'PCI\VEN_1002&DEV_7550'
        DriverVersion = '32.0.23027.2005'
        ConfigManagerErrorCode = 0
    }
    if (!(Test-AmdCandidate 26100 1 @($gpu) @()) -or
        (Test-AmdCandidate 19045 1 @($gpu) @()) -or
        (Test-AmdCandidate 26100 3 @($gpu) @())) { throw 'AMD GPU 或 Windows 版本判斷有誤' }
    $gpu.DriverVersion = '32.0.23025.1000'
    if (Test-AmdCandidate 26100 1 @($gpu) @()) { throw '不應用舊驅動安裝 AMD ROCm' }
    $gpu.DriverVersion = '32.0.23027.2005'
    $gpu.Name = 'AMD Radeon(TM) 890M Graphics'
    if (!(Test-AmdCandidate 26100 1 @($gpu) @('AMD Ryzen AI 9 HX 370 w/ Radeon 890M Graphics')) -or
        (Test-AmdCandidate 26100 1 @($gpu) @('AMD Ryzen 7 7840HS'))) { throw 'AMD Ryzen AI GPU 判斷有誤' }
    $parseTokens = $null
    $parseErrors = $null
    $installerAst = [System.Management.Automation.Language.Parser]::ParseInput($installerText, [ref]$parseTokens, [ref]$parseErrors)
    $selectCuda = $installerAst.Find({
        param($node)
        $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq 'Select-CudaVariant'
    }, $false)
    if ($parseErrors -or !$selectCuda) { throw '無法讀取 NVIDIA 驅動判斷' }
    . ([scriptblock]::Create($selectCuda.Extent.Text))
    if ((Select-CudaVariant @('560.94, 8.9','572.61, N/A','572.61, 3.5')) -or
        (Select-CudaVariant @('595.00, 6.1')) -ne 'cu126' -or
        (Select-CudaVariant @('561.17, 8.9')) -ne 'cu126' -or
        (Select-CudaVariant @('572.61, 6.1','572.61, 12.0')) -ne 'cu128') { throw 'NVIDIA 套件選擇有誤' }
    $powershell = "$env:SystemRoot/System32/WindowsPowerShell/v1.0/powershell.exe"
    $old = "$test\SubtitleCrew\0123456789AB"
    New-Item -ItemType Directory -Path "$old\scripts" -Force | Out-Null
    Set-Content "$old\subtitle-crew.exe" 'old'
    Set-Content "$old\scripts\screen_cards.py" 'old'
    Set-Content "$old\project.json" 'keep'
    $legacy = "$test\SubtitleCrew\字幕小隊.cmd"
    @('@echo off','start "" /D "%LOCALAPPDATA%\SubtitleCrew\0123456789AB" "%LOCALAPPDATA%\SubtitleCrew\0123456789AB\subtitle-crew.exe"') |
        Set-Content -LiteralPath $legacy -Encoding ASCII
    foreach ($step in '初次安裝','修復語音辨識工具','修復影片工具','重裝') {
        & $powershell -NoProfile -ExecutionPolicy Bypass -File $installer -TestInstall
        if ($LASTEXITCODE) { throw "$step 失敗" }
        $fingerprint = (Get-FileHash "$test/package/runtime.lock").Hash + (Get-FileHash "$test/package/asr-wheels.lock").Hash
        $id = (Get-FileHash -InputStream ([IO.MemoryStream]::new([Text.Encoding]::ASCII.GetBytes($fingerprint)))).Hash.Substring(0,12)
        $dir = "$test\SubtitleCrew\$id"
        $exe = "$dir\subtitle-crew.exe"
        foreach ($obsolete in $legacy, "$old\subtitle-crew.exe", "$old\scripts\screen_cards.py") {
            if (Test-Path -LiteralPath $obsolete) { throw "未移除 $obsolete" }
        }
        if ((Get-Content "$old\project.json") -ne 'keep') { throw '專案保留失敗' }
        $folder = (New-Object -ComObject Shell.Application).Namespace("$test\SubtitleCrew")
        $item = $folder.ParseName('字幕小隊.lnk').GetLink
        if ($item.Path -ne $exe) { throw '捷徑目標有誤' }
        $icon = ''
        $index = $item.GetIconLocation([ref]$icon)
        if ($index -ne 0 -or $icon -ne "$dir\logo.ico" -or
            (Get-FileHash $icon).Hash -ne (Get-FileHash "$test\package\logo.ico").Hash) { throw '捷徑圖示有誤' }
        if ((Get-FileHash $exe).Hash -ne (Get-FileHash "$test/package/subtitle-crew.exe").Hash) {
            throw '捷徑目標與本次建置不符。'
        }
        foreach ($file in 'cohere_asr.py','cohere_infer.py','cohere-model.json') {
            if ((Get-FileHash "$dir/scripts/$file").Hash -ne (Get-FileHash "$test/package/scripts/$file").Hash) {
                throw "安裝後 $file 內容不符"
            }
        }
        if ($step -eq '初次安裝') {
            # Force a failure after replacing the executable. The previous copy must return.
            Set-Content -LiteralPath $exe -Value 'previous'
            $handle = [IO.File]::Open("$test\package\logo.ico", 'Open', 'Read', 'None')
            try {
                $failed = Start-Process "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe" -ArgumentList (
                    '-NoProfile -ExecutionPolicy Bypass -File "' + $test.FullName + '\package\Install.ps1" -TestInstall'
                ) -Wait -PassThru -RedirectStandardError "$test\expected-error.log"
                if (!$failed.ExitCode -or (Get-Content -LiteralPath $exe) -ne 'previous') { throw '安裝失敗未還原舊版' }
            } finally { $handle.Dispose() }
            Remove-Item -LiteralPath "$dir/runtime/Lib/site-packages/torchaudio/functional/__init__.py"
        }
        if ($step -eq '修復語音辨識工具') {
            Remove-Item -LiteralPath "$dir/runtime/Library/bin/ffprobe.exe"
        }
    }
    $env:PATH = "$dir\runtime\Library\bin;$dir\runtime;$env:PATH"
    $env:TESSDATA_PREFIX = "$dir\runtime\share\tessdata"
    $python = "$dir\runtime\python.exe"
    $variant = & $python -I -c 'import torch; print(torch.version.cuda or str())'
    if ($LASTEXITCODE) { throw '無法檢查已安裝的辨識工具版本' }
    if (!$variant) {
        # Inject a candidate card and install only the small GPU torchaudio wheel to force a broken pair.
        $forcedCuda = $installerText.Replace('$cuda = Get-CudaVariant', '$cuda = ''cu128''')
        if ($forcedCuda -eq $installerText) { throw '未注入 NVIDIA 測試設備' }
        Set-Content -LiteralPath $installer -Value $forcedCuda -Encoding UTF8
        $gpuLock = "$test/package/asr-cu128.lock"
        $onlyAudio = Get-Content -LiteralPath $gpuLock | Where-Object { $_ -match '/torchaudio-' }
        if (!$onlyAudio) { throw 'CUDA 鎖檔缺少 torchaudio' }
        Set-Content -LiteralPath $gpuLock -Value $onlyAudio -Encoding ASCII
        $result = & $powershell -NoProfile -ExecutionPolicy Bypass -File $installer -TestInstall 3>&1
        $exitCode = $LASTEXITCODE
        $result | Write-Host
        if ($exitCode -or ($result -join "`n") -notlike '*NVIDIA GPU 加速工具安裝或驗證失敗*') { throw 'CUDA 安裝失敗後未切回 CPU' }
        & $python -I -c 'import torch, torchaudio; assert torch.version.cuda is None; assert torch.__version__ == torchaudio.__version__; assert torch.ones(1).sum().item() == 1'
        if ($LASTEXITCODE) { throw '未恢復完整的 CPU 辨識套件' }
    }
    if (!(Test-Path -LiteralPath "$dir/amd/ready")) {
        # Inject a candidate in the isolated package. Hosted Windows runners have no ROCm device.
        $forcedAmd = $installerText.Replace('$amdPending = Get-AmdCandidate $build', '$amdPending = $true')
        if ($forcedAmd -eq $installerText) { throw '未注入 AMD 測試設備' }
        Set-Content -LiteralPath $installer -Value $forcedAmd -Encoding UTF8
        if ($FullAmd) {
            $helperText = Get-Content -LiteralPath $amdHelper -Raw
            $probeText = $helperText.Replace('for index in range(torch.cuda.device_count()):',
                "print('AMD_COHERE_IMPORTS_OK')`r`nfor index in range(torch.cuda.device_count()):")
            if ($probeText -eq $helperText) { throw '未啟用 AMD 匯入驗收' }
            Set-Content -LiteralPath $amdHelper -Value $probeText -Encoding UTF8
        } else {
            # Exercise the downloaded Python and its pip without fetching gigabytes on every CI run.
            'invalid-requirement==invalid==version' |
                Set-Content -LiteralPath "$test/package/asr-amd.lock" -Encoding ASCII
        }
        $cpuHash = (Get-FileHash -LiteralPath $python).Hash
        $result = & $powershell -NoProfile -ExecutionPolicy Bypass -File $installer -TestInstall 3>&1
        $exitCode = $LASTEXITCODE
        $result | Write-Host
        $output = $result -join "`n"
        if ($exitCode -or $output -notlike '*AMD GPU 的 Python 3.12 執行環境已就緒*' -or
            $output -notlike '*AMD ROCm 加速工具安裝或驗證失敗*' -or
            (Test-Path -LiteralPath "$dir/amd/ready") -or (Get-FileHash -LiteralPath $python).Hash -ne $cpuHash) {
            throw 'AMD 工具失敗時未保留原辨識環境'
        }
        if ($FullAmd -and $output -notlike '*AMD_COHERE_IMPORTS_OK*') { throw 'AMD ROCm 或 Cohere 匯入失敗' }
        & $python -I -c 'import torch, torchaudio; assert torch.__version__ == torchaudio.__version__; assert torch.ones(1).sum().item() == 1'
        if ($LASTEXITCODE) { throw 'AMD 安裝後原辨識工具無法啟動' }
    }
    & "$dir\runtime\Library\bin\ffmpeg.exe" -v error -f lavfi -i color=white:s=640x240:d=2 -c:v mpeg4 "$test\影片.mp4"
    if ($LASTEXITCODE) { throw '無法建立合成影片' }
    "1`n00:00:00,000 --> 00:00:01,000`nTest`n" | Set-Content "$test\字幕.srt" -Encoding utf8
    & "$dir\runtime\python.exe" -X utf8 "$dir\scripts\screen_cards.py" "$test\影片.mp4" "$test\字幕.srt" "$test\out" http://127.0.0.1:1 mock "$test\cache"
    if ($LASTEXITCODE -or !(Test-Path "$test\cache\ocr\00000001.tsv")) { throw '影片取樣或字卡工具驗收失敗。' }
    $env:PATH = $oldPath
    $env:TESSDATA_PREFIX = $oldTess
    if ($SkipWindow) { Write-Host '安裝、工具修復、重裝及字卡通過，略過開窗。'; return }
    $app = Start-Process -FilePath $exe -WorkingDirectory $dir -PassThru
    try {
        for ($i = 0; $i -lt 30; $i++) {
            Start-Sleep -Seconds 1
            $app.Refresh()
            if ($app.HasExited) { throw '程式提早結束。' }
            if ($app.MainWindowHandle -and $app.Responding -and $app.MainWindowTitle -like '*字幕小隊*') {
                Write-Host '安裝、修復、重裝、主視窗均通過。'
                return
            }
        }
        throw '未偵測到可操作的主視窗。'
    } finally {
        if (!$app.HasExited) {
            $null = $app.CloseMainWindow()
            if (!$app.WaitForExit(5000)) { $app.Kill(); $app.WaitForExit() }
        }
    }
} finally {
    $env:PATH = $oldPath
    $env:TESSDATA_PREFIX = $oldTess
    $env:LOCALAPPDATA = $previous
    Remove-Item -LiteralPath $test.FullName -Recurse -Force
}
