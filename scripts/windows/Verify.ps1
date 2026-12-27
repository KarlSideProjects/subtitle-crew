#requires -Version 5.1
param([switch]$SkipWindow)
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
    $old = "$test\SubtitleCrew\0123456789AB"
    New-Item -ItemType Directory -Path "$old\scripts" -Force | Out-Null
    Set-Content "$old\subtitle-crew.exe" 'old'
    Set-Content "$old\scripts\screen_cards.py" 'old'
    Set-Content "$old\project.json" 'keep'
    $legacy = "$test\SubtitleCrew\字幕小隊.cmd"
    @('@echo off','start "" /D "%LOCALAPPDATA%\SubtitleCrew\0123456789AB" "%LOCALAPPDATA%\SubtitleCrew\0123456789AB\subtitle-crew.exe"') |
        Set-Content -LiteralPath $legacy -Encoding ASCII
    foreach ($step in '初次安裝','修復語音辨識工具','修復影片工具','重裝') {
        & "$env:SystemRoot/System32/WindowsPowerShell/v1.0/powershell.exe" -NoProfile -ExecutionPolicy Bypass -File "$test/package/Install.ps1" -TestInstall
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
