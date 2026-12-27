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
    $drive = $null
    try {
        # libarchive may fail to extract packages under a non-ASCII profile path.
        foreach ($letter in 90..68) {
            $candidate = ([char]$letter).ToString() + ':'
            if ([IO.DriveInfo]::GetDrives().Name -contains "$candidate\") { continue }
            & "$env:SystemRoot\System32\subst.exe" $candidate $base | Out-Null
            if (!$LASTEXITCODE) { $drive = $candidate; break }
        }
        if (!$drive) { throw '安裝時需要一個暫時可用的磁碟代號。' }
        $env:MAMBA_ROOT_PREFIX = "$drive\cache"
        $work = "$drive\$($temp.Name)"
        [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
        function Get-VerifiedArchive($url, $hash) {
            $name = $url.Split('/')[-1]
            Write-Host "正在下載 $name"
            $archive = "$work\$name"
            Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $archive -TimeoutSec 180
            if ((Get-FileHash -LiteralPath $archive).Hash -ne $hash) {
                throw "下載檔 $name 驗證失敗，已停止安裝。"
            }
            return $archive
        }
        $zip = Get-VerifiedArchive 'https://api.nuget.org/v3-flatcontainer/7-zip.commandline/25.1.0/7-zip.commandline.25.1.0.nupkg' 'ff4901e41cecf902c2d49b06cc836a2cb170d09ab934dc9e5d2fc5bfed7878a9'
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        [IO.Compression.ZipFile]::ExtractToDirectory($zip, "$work\unpack")
        $seven = "$work\unpack\tools\x64\7za.exe"
        function Get-Bootstrap($url, $hash, $files) {
            $archive = Get-VerifiedArchive $url $hash
            Write-Host "正在解壓縮 $([IO.Path]::GetFileName($archive))"
            & $seven x -y -bso0 "-o$work" $archive
            if ($LASTEXITCODE) { throw "無法解開 $archive，退出碼 $LASTEXITCODE" }
            $tar = $archive.Substring(0, $archive.Length - 4)
            & $seven x -y -bso0 "-o$work" $tar @files
            if ($LASTEXITCODE) { throw "無法解開 $tar，退出碼 $LASTEXITCODE" }
        }
        # micromamba itself imports the VC runtime, even before it installs packages.
        Get-Bootstrap 'https://repo.anaconda.com/pkgs/main/win-64/vc14_runtime-14.44.35208-h4927774_12.tar.bz2' 'ceba0ddff4d4cd6cea03558cc5b2583bc679a83c39b2c86defcc022904cefa19' @(
            'Library/bin/msvcp140.dll','Library/bin/msvcp140_atomic_wait.dll',
            'Library/bin/vcruntime140.dll','Library/bin/vcruntime140_1.dll'
        )
        Get-Bootstrap 'https://conda.anaconda.org/conda-forge/win-64/micromamba-2.10.0-1.tar.bz2' '5f16d17c6f363188752199f35792427e5cd3fb273490858213468969091064c9' @('Library/bin/micromamba.exe')
        $mamba = "$work\Library\bin\micromamba.exe"
        Write-Host "正在檢查安裝工具…"
        & $mamba --version
        if ($LASTEXITCODE) { throw ("micromamba 無法啟動，退出碼 {0} (0x{0:X8})。" -f $LASTEXITCODE) }
        Copy-Item -LiteralPath $lock -Destination "$work\runtime.lock"
        $log = Join-Path $base 'install-error.log'
        $options = "create --no-rc -y -p $drive\$id\runtime -f $work\runtime.lock"
        $process = Start-Process -FilePath $mamba -ArgumentList $options -Wait -PassThru -NoNewWindow -RedirectStandardError $log
        $result = $process.ExitCode
        if ($result -ne 0) {
            Get-Content -LiteralPath $log -Tail 10
            throw ("micromamba 安裝工具失敗，退出碼 {0} (0x{0:X8})。錯誤紀錄位於 {1}" -f $result, $log)
        }
        Test-Runtime
    } finally {
        if ($drive) { & "$env:SystemRoot\System32\subst.exe" $drive /D }
        Remove-Item -LiteralPath $temp.FullName -Recurse -Force
    }
}
Write-Host '正在安裝字幕小隊與桌面捷徑…'
Copy-Item -LiteralPath "$runtime\vcruntime140.dll" -Destination $homeDir -Force
Copy-Item -LiteralPath "$PSScriptRoot\scripts\screen_cards.py" -Destination "$homeDir\scripts" -Force
Copy-Item -LiteralPath "$PSScriptRoot\subtitle-crew.exe" -Destination $exe -Force
Copy-Item -LiteralPath "$PSScriptRoot\LICENSE" -Destination $homeDir -Force
$desktop = if ($TestInstall) { $base } else { [Environment]::GetFolderPath('DesktopDirectory') }
$target = "%LOCALAPPDATA%\SubtitleCrew\$id\subtitle-crew.exe"
try {
    $link = (New-Object -ComObject WScript.Shell).CreateShortcut("$desktop\字幕小隊.lnk")
    $link.TargetPath = $target
    $link.WorkingDirectory = "%LOCALAPPDATA%\SubtitleCrew\$id"
    $link.Save()
    if (!(Test-Path -LiteralPath "$desktop\字幕小隊.lnk")) { throw '未建立捷徑' }
} catch {
    # WScript.Shell can reject paths outside the system code page.
    Write-Host '系統無法建立捷徑，改用桌面的「字幕小隊.cmd」啟動。'
    @('@echo off', ('start "" /D "%LOCALAPPDATA%\SubtitleCrew\' + $id + '" "' + $target + '"')) |
        Set-Content -LiteralPath "$desktop\字幕小隊.cmd" -Encoding ASCII
}
if (!$TestInstall) { Start-Process -FilePath $exe -WorkingDirectory $homeDir }
