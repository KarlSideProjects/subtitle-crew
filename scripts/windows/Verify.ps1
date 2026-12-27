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
    $link = "$test\SubtitleCrew\字幕小隊.lnk"
    foreach ($step in '初次安裝','修復','重裝') {
        & "$env:SystemRoot/System32/WindowsPowerShell/v1.0/powershell.exe" -NoProfile -ExecutionPolicy Bypass -File "$test/package/Install.ps1" -TestInstall
        if ($LASTEXITCODE) { throw "$step 失敗" }
        $id = (Get-FileHash "$test/package/runtime.lock").Hash.Substring(0,12)
        $dir = "$test\SubtitleCrew\$id"
        $exe = "$dir\subtitle-crew.exe"
        if (Test-Path -LiteralPath $link) {
            $target = (New-Object -ComObject WScript.Shell).CreateShortcut($link).TargetPath
            if ([Environment]::ExpandEnvironmentVariables($target) -ne $exe) { throw '捷徑目標有誤' }
        } else {
            $line = (Get-Content -LiteralPath "$test\SubtitleCrew\字幕小隊.cmd")[-1]
            if (![Environment]::ExpandEnvironmentVariables($line).EndsWith('"' + $exe + '"')) { throw '啟動檔目標有誤' }
        }
        if ((Get-FileHash $exe).Hash -ne (Get-FileHash "$test/package/subtitle-crew.exe").Hash) {
            throw '捷徑目標與本次建置不符。'
        }
        if ($step -eq '初次安裝') {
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
    if ($SkipWindow) { Write-Host '安裝、修復、重裝及字卡通過，略過開窗。'; return }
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
