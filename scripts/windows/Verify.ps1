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
    $invokeTool = $installerAst.Find({
        param($node)
        $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq 'Invoke-Tool'
    }, $false)
    . ([scriptblock]::Create($invokeTool.Extent.Text))
    $runtime = $test.FullName
    $ping = "$env:SystemRoot\System32\ping.exe"
    if (!(Invoke-Tool 30 $ping '-n 1 127.0.0.1')) { throw '工具輸出未傳回' }
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $caught = $null
    # The hung tool is a grandchild, as with launchers that start the real program.
    try { Invoke-Tool 2 "$env:SystemRoot\System32\cmd.exe" '/c ping.exe -n 97 127.0.0.1' } catch [TimeoutException] { $caught = $_ }
    if (!$caught -or $timer.Elapsed.TotalSeconds -gt 20) { throw '卡住的工具未在時限內停止' }
    if (Get-CimInstance Win32_Process -Filter "Name = 'ping.exe'" | Where-Object { $_.CommandLine -like '*-n 97*' }) { throw '卡住的工具仍在執行' }
    Write-Host '卡住的工具會在時限內停止。'
    $powershell = (Get-Item -LiteralPath "$env:SystemRoot/System32/WindowsPowerShell/v1.0/powershell.exe").FullName
    $updateMarker = Join-Path $test.FullName '更新完成'
    $updateSource = New-Item -ItemType Directory -Path "$test/update-source"
    $updateFixture = Join-Path $test.FullName 'update-fixture.zip'
    $previousTemp = $env:TMP
    $env:TMP = $test.FullName
    try {
        @'
param([switch]$TestInstall, [int]$FromProcess)
if (!$TestInstall -or $FromProcess -ne 4242) { exit 8 }
Set-Content -LiteralPath "$env:LOCALAPPDATA/更新完成" -Value 'ran'
'@ | Set-Content -LiteralPath "$updateSource/Install.ps1" -Encoding Unicode
        Compress-Archive -LiteralPath "$updateSource/Install.ps1" -DestinationPath $updateFixture
        foreach ($case in '雜湊錯誤','正常更新','安裝失敗') {
            if ($case -eq '安裝失敗') {
                'exit 7' | Set-Content -LiteralPath "$updateSource/Install.ps1"
                Compress-Archive -LiteralPath "$updateSource/Install.ps1" -DestinationPath $updateFixture -Force
            }
            $work = New-Item -ItemType Directory -Path "$test/subtitle-crew-update-$([guid]::NewGuid().ToString('N'))"
            $updateZip = Join-Path $work.FullName 'SubtitleCrew-Windows-x64.zip'
            Copy-Item -LiteralPath $updateFixture -Destination $updateZip
            Copy-Item -LiteralPath "$PSScriptRoot/Update.ps1" -Destination $work.FullName
            $hash = if ($case -eq '雜湊錯誤') { '0' * 64 } else { (Get-FileHash -LiteralPath $updateZip).Hash.ToLowerInvariant() }
            $updateArgs = '-NoProfile -ExecutionPolicy Bypass -File "' + $work.FullName +
                '\Update.ps1" 4242 "' + $updateZip + '" ' + $hash + ' -TestInstall'
            $updateLog = Join-Path $test.FullName 'update.log'
            $updating = Start-Process -FilePath $powershell -ArgumentList $updateArgs -PassThru -RedirectStandardOutput $updateLog
            $null = $updating.Handle
            try {
                if (!$updating.WaitForExit(30000)) { throw '更新未在時限內結束。' }
                $updated = $case -eq '正常更新'
                $progress = Get-Content -LiteralPath $updateLog -Raw -Encoding UTF8
                if ($progress -notlike '*正在核對更新檔*' -or ($progress -like '*安裝未完成：*') -eq $updated) { throw "更新進度紀錄有誤（$case）。" }
                if (($updating.ExitCode -eq 0) -ne $updated -or
                    (Test-Path -LiteralPath $updateMarker) -ne $updated -or
                    (Test-Path -LiteralPath $work.FullName)) {
                    throw "Windows 更新驗收失敗（$case）。"
                }
                if ($updated) { Remove-Item -LiteralPath $updateMarker }
            } finally {
                if (!$updating.HasExited) { $updating.Kill(); $updating.WaitForExit() }
            }
        }
        Write-Host 'Windows 更新進度、雜湊拒收、安裝失敗與暫存清理通過。'
    } finally {
        $env:TMP = $previousTemp
    }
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
            # Exercise the first-launch rollback with an actual process that exits before showing a window.
            $shortcut = "$test\SubtitleCrew\字幕小隊.lnk"
            $linkHash = (Get-FileHash -LiteralPath $shortcut).Hash
            $crashInstaller = "$test\package\Crash.ps1"
            $crash = $installerText.Replace('if (!$TestInstall) { Confirm-FirstStart $exe }',
                'Confirm-FirstStart "$PSScriptRoot\ExitEarly.exe"')
            if ($crash -eq $installerText) { throw '未能注入首次啟動失敗測試' }
            Add-Type -TypeDefinition 'public class ExitEarly { public static int Main() { System.IO.File.WriteAllText("crash-marker", "ran"); return 7; } }' -OutputAssembly "$test\package\ExitEarly.exe" -OutputType WindowsApplication
            Set-Content -LiteralPath $crashInstaller -Value $crash -Encoding UTF8
            $failed = Start-Process $powershell -ArgumentList (
                '-NoProfile -ExecutionPolicy Bypass -File "' + $crashInstaller + '" -TestInstall'
            ) -Wait -PassThru -RedirectStandardError "$test\early-exit.log"
            if (!$failed.ExitCode -or (Get-Content -LiteralPath $exe) -ne 'previous' -or
                ($linkHash -ne (Get-FileHash -LiteralPath $shortcut).Hash) -or
                (Get-Content "$old\project.json") -ne 'keep' -or
                !(Test-Path -LiteralPath "$dir\crash-marker")) {
                throw '首次啟動失敗時未還原程式、捷徑或保留專案'
            }
            Write-Host '首次啟動失敗的還原驗收通過。'
            Remove-Item -LiteralPath "$dir/runtime/Lib/site-packages/torchaudio/functional/__init__.py"
        }
        if ($step -eq '修復語音辨識工具') {
            Remove-Item -LiteralPath "$dir/runtime/Library/bin/ffprobe.exe"
        }
    }
    # A slow check must keep the installed tools, instead of downloading them again.
    $slowInstaller = "$test\package\Slow.ps1"
    $slow = $installerText.Replace('Test-Runtime 60', 'Test-Runtime 0')
    if ($slow -eq $installerText) { throw '未能注入檢查逾時測試' }
    Set-Content -LiteralPath $slowInstaller -Value $slow -Encoding UTF8
    $abandoned = New-Item -ItemType Directory -Path "$test\SubtitleCrew\work-abandoned"
    $result = & $powershell -NoProfile -ExecutionPolicy Bypass -File $slowInstaller -TestInstall -FromProcess 2147483647
    $exitCode = $LASTEXITCODE
    $output = $result -join "`n"
    if ($exitCode -or $output -notlike '*先沿用現有工具*' -or $output -like '*正在下載*' -or $output -notlike '*更新完成*' -or
        (Test-Path -LiteralPath $abandoned.FullName) -or (Get-FileHash $exe).Hash -ne (Get-FileHash "$test/package/subtitle-crew.exe").Hash) {
        $result | Write-Host
        throw '工具檢查逾時後未沿用現有工具完成更新'
    }
    Write-Host '工具檢查逾時仍可完成更新。'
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
            # Exercise the relocated runtime without relying on the staging drive.
            $guard = @'
import os, warnings
assert os.environ.get('ROCM_SDK_TARGET_FAMILY') == 'custom'
warnings.filterwarnings('error', r'torchaudio\.functional\._alignment\.forced_align has been deprecated\.', UserWarning)
import torch, torchaudio
'@
            $probeText = $helperText.Replace('import torch, torchaudio', $guard)
            if ($probeText -eq $helperText) { throw '未啟用 AMD 搬移後的路徑驗收' }
            $probeText = $probeText.Replace('for index in range(torch.cuda.device_count()):',
                "print('AMD_COHERE_IMPORTS_OK')`r`nfor index in range(torch.cuda.device_count()):")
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
    Push-Location $test.FullName
    try {
        [IO.File]::WriteAllText("$test\line0.txt", 'Preview 100% 字幕小隊', [Text.UTF8Encoding]::new($false))
        $font = ($env:SystemRoot -replace '\\','/' -replace ':','\:') + '/Fonts/arial.ttf'
        $overlay = "scale=-2:720,drawtext=fontfile='$font':textfile=line0.txt:expansion=none:fontsize=44:fontcolor=0xffffff:box=1:boxcolor=0x000000@1.00:boxborderw=3:x=(w-text_w)/2:y=h-text_h-42:enable='gte(t,0.000)*lt(t,1.000)'"
        & "$dir\runtime\Library\bin\ffmpeg.exe" -v error -i "$test\影片.mp4" -vf $overlay -frames:v 1 -f null -
        if ($LASTEXITCODE) { throw '無法在合成影片上疊字' }
    } finally { Pop-Location }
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
