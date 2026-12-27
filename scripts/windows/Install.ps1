#requires -Version 5.1
param([switch]$TestInstall)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
if ($env:OS -ne 'Windows_NT' -or $env:PROCESSOR_ARCHITECTURE -ne 'AMD64' -or (Get-ItemPropertyValue 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion' CurrentBuildNumber) -as [int] -lt 19041) {
    throw '需要 x64 Windows 10 2004 以上版本或 Windows 11。'
}
$base = Join-Path $env:LOCALAPPDATA 'SubtitleCrew'
$lock = Join-Path $PSScriptRoot 'runtime.lock'
$id = (Get-FileHash -LiteralPath $lock).Hash.Substring(0,12)
$homeDir = Join-Path $base $id
$runtime = Join-Path $homeDir 'runtime'
$bin = Join-Path $runtime 'Library\bin'
$exe = Join-Path $homeDir 'subtitle-crew.exe'
$env:PATH = "$bin;$runtime;$env:PATH"
$env:TESSDATA_PREFIX = 'share\tessdata'


function Test-Runtime {
    if (!(Test-Path -LiteralPath "$runtime\vcruntime140.dll")) { throw '缺少 Visual C++ 執行庫' }
    foreach ($tool in 'ffmpeg','ffprobe','ffplay') {
        & "$bin\$tool.exe" -version | Out-Null
        if ($LASTEXITCODE) { throw "$tool 無法啟動" }
    }
    Push-Location -LiteralPath $runtime
    try { $langs = & "$bin\tesseract.exe" --list-langs }
    finally { Pop-Location }
    if ($LASTEXITCODE -or $langs -notcontains 'eng') { throw '缺少英文 OCR 字庫' }
    & "$runtime\python.exe" -I -c 'import ssl, urllib.request, csv, concurrent.futures, subprocess'
    if ($LASTEXITCODE) { throw 'Python 無法啟動' }
}

if (Get-Process -Name subtitle-crew -ErrorAction SilentlyContinue) {
    throw '請關閉字幕小隊再重新安裝。'
}
New-Item -ItemType Directory -Force -Path "$homeDir\scripts" | Out-Null
$ready = $false
if (Test-Path -LiteralPath "$runtime\python.exe") {
    try { Test-Runtime; $ready = $true } catch { Write-Host '正在修復執行工具…' }
}
if (!$ready) {
    Write-Host '正在從 conda-forge 下載影片和字卡工具，首次約 292 MB。若中斷，請重新執行 Install.cmd。'
    $temp = New-Item -ItemType Directory -Path (Join-Path $base ([guid]::NewGuid().ToString()))
    try {
        [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
        function Get-Bootstrap($url, $hash, $files) {
            $name = $url.Split('/')[-1]
            $archive = Join-Path $temp.FullName $name
            Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $archive -TimeoutSec 180
            if ((Get-FileHash -LiteralPath $archive).Hash -ne $hash) {
                throw "下載檔 $name 驗證失敗，已停止安裝。"
            }
            Push-Location -LiteralPath $temp.FullName
            try { & "$env:SystemRoot\System32\tar.exe" -xf $name @files }
            finally { Pop-Location }
            if ($LASTEXITCODE) { throw "無法解壓縮 $name。" }
        }
        # micromamba itself imports the VC runtime, even before it installs packages.
        Get-Bootstrap 'https://repo.anaconda.com/pkgs/main/win-64/vc14_runtime-14.44.35208-h4927774_12.tar.bz2' 'ceba0ddff4d4cd6cea03558cc5b2583bc679a83c39b2c86defcc022904cefa19' @(
            'Library/bin/msvcp140.dll','Library/bin/msvcp140_atomic_wait.dll',
            'Library/bin/vcruntime140.dll','Library/bin/vcruntime140_1.dll'
        )
        Get-Bootstrap 'https://conda.anaconda.org/conda-forge/win-64/micromamba-2.10.0-1.tar.bz2' '5f16d17c6f363188752199f35792427e5cd3fb273490858213468969091064c9' @('Library/bin/micromamba.exe')
        $mamba = "$($temp.FullName)\Library\bin\micromamba.exe"
        & $mamba --version
        if ($LASTEXITCODE) { throw ("micromamba 無法啟動，退出碼 {0} (0x{0:X8})。" -f $LASTEXITCODE) }
        # libarchive may fail to extract packages under a non-ASCII profile path.
        $drive = $null
        foreach ($letter in 90..68) {
            $candidate = ([char]$letter).ToString() + ':'
            if ([IO.DriveInfo]::GetDrives().Name -contains "$candidate\") { continue }
            & "$env:SystemRoot\System32\subst.exe" $candidate $base | Out-Null
            if (!$LASTEXITCODE) { $drive = $candidate; break }
        }
        if (!$drive) { throw '安裝時需要一個暫時可用的磁碟代號。' }
        try {
            $env:MAMBA_ROOT_PREFIX = "$drive\cache"
            Copy-Item -LiteralPath $lock -Destination "$($temp.FullName)\runtime.lock"
            $log = Join-Path $base 'install-error.log'
            $options = "create --no-rc -y -p $drive\$id\runtime -f $drive\$($temp.Name)\runtime.lock"
            $process = Start-Process -FilePath $mamba -ArgumentList $options -Wait -PassThru -NoNewWindow -RedirectStandardError $log
            $result = $process.ExitCode
        } finally {
            & "$env:SystemRoot\System32\subst.exe" $drive /D
        }
        if ($result -ne 0) {
            Get-Content -LiteralPath $log -Tail 10
            throw ("micromamba 安裝工具失敗，退出碼 {0} (0x{0:X8})。錯誤紀錄位於 {1}" -f $result, $log)
        }
        Test-Runtime
    } finally {
        Remove-Item -LiteralPath $temp.FullName -Recurse -Force
    }
}
Write-Host '正在安裝字幕小隊與桌面捷徑…'
Copy-Item -LiteralPath "$runtime\vcruntime140.dll" -Destination $homeDir -Force
Copy-Item -LiteralPath "$PSScriptRoot\scripts\screen_cards.py" -Destination "$homeDir\scripts" -Force
Copy-Item -LiteralPath "$PSScriptRoot\subtitle-crew.exe" -Destination $exe -Force
Copy-Item -LiteralPath "$PSScriptRoot\LICENSE" -Destination $homeDir -Force
$desktop = if ($TestInstall) { $base } else { [Environment]::GetFolderPath('DesktopDirectory') }
$link = (New-Object -ComObject WScript.Shell).CreateShortcut((Join-Path $desktop '字幕小隊.lnk'))
$link.TargetPath = $exe
$link.WorkingDirectory = $homeDir
$link.Save()
if (!$TestInstall) { Start-Process -FilePath $exe -WorkingDirectory $homeDir }
