#requires -Version 5.1
param([switch]$TestInstall)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$build = (Get-ItemPropertyValue 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion' CurrentBuildNumber) -as [int]
if ($env:OS -ne 'Windows_NT' -or $env:PROCESSOR_ARCHITECTURE -ne 'AMD64' -or $build -lt 19041) {
    throw '需要 x64 Windows 10 2004 以上版本或 Windows 11。'
}
$base = Join-Path $env:LOCALAPPDATA 'SubtitleCrew'
$lock = Join-Path $PSScriptRoot 'runtime.lock'
$asrLock = Join-Path $PSScriptRoot 'asr-wheels.lock'
$amdLock = Join-Path $PSScriptRoot 'asr-amd.lock'
. "$PSScriptRoot\InstallAmd.ps1"
$fingerprint = (Get-FileHash -LiteralPath $lock).Hash + (Get-FileHash -LiteralPath $asrLock).Hash
$id = (Get-FileHash -InputStream ([IO.MemoryStream]::new([Text.Encoding]::ASCII.GetBytes($fingerprint)))).Hash.Substring(0,12)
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
    $variant = & "$runtime\python.exe" -I -c "import torch, torchaudio, numpy; from torchaudio.functional import forced_align, merge_tokens; from transformers import AutoProcessor, AutoModelForSpeechSeq2Seq; from transformers.models.cohere_asr_v2.modeling_cohere_asr_v2 import CohereAsrV2ForConditionalGeneration; assert torch.__version__ == torchaudio.__version__; assert torch.ones(1).sum().item() == 1; print('cu' + torch.version.cuda.replace('.', '') if torch.version.cuda else 'cpu')"
    if ($LASTEXITCODE -or $variant -notin 'cpu','cu126','cu128') { throw 'Cohere 語音辨識工具無法啟動' }
    return $variant
}

function Select-CudaVariant($adapters) {
    # These driver and compute capability ranges match the pinned PyTorch 2.10 Windows wheels.
    $variant = $null
    foreach ($adapter in $adapters) {
        if ($adapter -notmatch '^\s*(\d+\.\d+),\s*(\d+)\.\d+\s*$') { continue }
        $driver = [version]$Matches[1]
        $architecture = [int]$Matches[2]
        if ($driver -ge [version]'572.61' -and $architecture -in 7,8,9,10,12) { return 'cu128' }
        if ($driver -ge [version]'561.17' -and $architecture -in 5,6,7,8,9) { $variant = 'cu126' }
    }
    return $variant
}

function Get-CudaVariant {
    if ($env:CUDA_VISIBLE_DEVICES -in '', '-1') { return }
    $smi = @(
        "$env:SystemRoot\System32\nvidia-smi.exe"
        "$env:ProgramFiles\NVIDIA Corporation\NVSMI\nvidia-smi.exe"
    ) | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
    if (!$smi) { return }
    try {
        $adapters = & $smi '--query-gpu=driver_version,compute_cap' '--format=csv,noheader,nounits'
        if ($LASTEXITCODE -eq 0) { Select-CudaVariant $adapters }
    } catch {
        Write-Host '無法查詢 NVIDIA 顯示卡，將使用 CPU。'
    }
}

if (Get-Process -Name subtitle-crew -ErrorAction SilentlyContinue) {
    throw '請關閉字幕小隊再重新安裝。'
}
function Test-Link($path) {
    return (Test-Path -LiteralPath $path) -and ((Get-Item -LiteralPath $path -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0
}
if ((Test-Link $homeDir) -or (Test-Link "$homeDir\scripts")) { throw '安裝目錄不可使用連結。' }
New-Item -ItemType Directory -Force -Path "$homeDir\scripts" | Out-Null
$ready = $false
$installedVariant = $null
if (Test-Path -LiteralPath "$runtime\python.exe") {
    try { $installedVariant = Test-Runtime; $ready = $true } catch { Write-Host '正在修復執行工具…' }
}
$cuda = Get-CudaVariant
$amdPending = Get-AmdCandidate $build
if ($amdPending) {
    try {
        $amdFingerprint = (Get-FileHash -LiteralPath $amdLock).Hash
        if (Test-Link "$homeDir\amd") { throw 'AMD 工具目錄不可使用連結' }
        $marker = "$homeDir\amd\ready"
        if ((Test-Path -LiteralPath $marker -PathType Leaf) -and (Get-Content -LiteralPath $marker) -eq $amdFingerprint) {
            Test-AmdRuntime "$homeDir\amd"
            $amdPending = $false
        }
    } catch {
        Write-Host '將重新檢查 AMD ROCm 工具。'
    }
}
$cudaPending = $cuda -and $cuda -ne $installedVariant
if (!$ready -or $cudaPending -or $amdPending) {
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
        if (!$ready) {
            Write-Host '正在下載影片、字卡和語音辨識工具，首次約 462 MB。若中斷，請重新執行 Install.cmd。'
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
        }
        $python = "$drive\$id\runtime\python.exe"
        function Install-Wheels($requirements, $cache) {
            & $python -I -X utf8 -m pip --isolated --disable-pip-version-check install --progress-bar off --no-warn-script-location --no-index --only-binary=:all: --no-deps --require-hashes --force-reinstall @cache -r $requirements
            if ($LASTEXITCODE) { throw '語音辨識依賴安裝失敗，請檢查網路及磁碟空間後重新執行 Install.cmd。' }
        }
        $cpuCache = @('--cache-dir', "$drive\cache\pip")
        if (!$ready) {
            Copy-Item -LiteralPath $asrLock -Destination "$work\asr-wheels.lock"
            Write-Host '正在安裝 Cohere Transcribe 2.0 的本機 CPU 依賴…'
            Install-Wheels "$work\asr-wheels.lock" $cpuCache
            $installedVariant = Test-Runtime
        }
        if ($cuda -and $cuda -ne $installedVariant) {
            $size = if ($cuda -eq 'cu128') { '2.87 GB' } else { '2.59 GB' }
            Write-Host "偵測到相容的 NVIDIA GPU，正在下載加速工具（約 $size）…"
            try {
                Copy-Item -LiteralPath "$PSScriptRoot\asr-$cuda.lock" -Destination "$work\asr-cuda.lock"
                Install-Wheels "$work\asr-cuda.lock" @('--no-cache-dir')
                if ((Test-Runtime) -ne $cuda) { throw 'CUDA 套件版本不符' }
                $probe = @'
import torch
for index in range(torch.cuda.device_count()):
    try:
        x = torch.ones((4, 4), device=f'cuda:{index}')
        if (x @ x).sum().item() == 64:
            raise SystemExit(0)
    except RuntimeError:
        continue
raise SystemExit(1)
'@
                & $python -I -c $probe
                if ($LASTEXITCODE) { throw 'NVIDIA GPU 運算驗證失敗' }
                Write-Host 'NVIDIA GPU 加速已就緒。'
            } catch {
                Write-Warning "NVIDIA GPU 加速工具安裝或驗證失敗。GPU 無法使用時將切換到 CPU。$($_.Exception.Message)"
                $previousReady = $false
                try { $previousReady = (Test-Runtime) -eq $installedVariant } catch {}
                if (!$previousReady) {
                    Get-Content -LiteralPath $asrLock | Where-Object { $_ -match '/whl/cpu/' } |
                        Set-Content -LiteralPath "$work\asr-cpu.lock" -Encoding ASCII
                    Install-Wheels "$work\asr-cpu.lock" $cpuCache
                    if ((Test-Runtime) -ne 'cpu') { throw 'CPU 語音辨識工具無法還原' }
                }
            }
        }
        if ($amdPending) {
            try { Install-AmdRuntime } catch {
                Write-Warning "AMD ROCm 加速工具安裝或驗證失敗，將沿用現有語音辨識工具。$($_.Exception.Message)"
            }
        }
    } catch {
        if (!$drive -and $ready -and !$cudaPending) {
            Write-Warning "無法為 AMD 加速工具配置暫時磁碟代號，將沿用現有語音辨識工具。$($_.Exception.Message)"
        } else { throw }
    } finally {
        try {
            $cleanup = if ($drive) { "$drive\$($temp.Name)" } else { $temp.FullName }
            Remove-Item -LiteralPath $cleanup -Recurse -Force
        } catch {
            Write-Warning "暫存工具無法完全清除。$($_.Exception.Message)"
        } finally {
            if ($drive) { & "$env:SystemRoot\System32\subst.exe" $drive /D }
        }
    }
}
Write-Host '正在安裝字幕小隊與桌面捷徑…'
# IShellLinkW preserves paths outside the Windows system code page.
Add-Type -TypeDefinition @'
using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Runtime.InteropServices.ComTypes;
[ComImport, Guid("00021401-0000-0000-C000-000000000046")]
class ShellLink {}
[ComImport, InterfaceType(ComInterfaceType.InterfaceIsIUnknown), Guid("000214F9-0000-0000-C000-000000000046")]
interface IShellLinkW {
    void GetPath(); void GetIDList(); void SetIDList(); void GetDescription(); void SetDescription();
    void GetWorkingDirectory();
    void SetWorkingDirectory([MarshalAs(UnmanagedType.LPWStr)] string path);
    void GetArguments(); void SetArguments(); void GetHotkey(); void SetHotkey();
    void GetShowCmd(); void SetShowCmd(); void GetIconLocation();
    void SetIconLocation([MarshalAs(UnmanagedType.LPWStr)] string path, int index);
    void SetRelativePath(); void Resolve();
    void SetPath([MarshalAs(UnmanagedType.LPWStr)] string path);
}
public static class CrewLink {
    public static void Save(string link, string exe, string icon) {
        var shortcut = (IShellLinkW)new ShellLink();
        shortcut.SetPath(exe);
        shortcut.SetWorkingDirectory(Path.GetDirectoryName(exe));
        shortcut.SetIconLocation(icon, 0);
        ((IPersistFile)shortcut).Save(link, true);
    }
}
'@

$desktop = if ($TestInstall) { $base } else { [Environment]::GetFolderPath('DesktopDirectory') }
$shortcut = Join-Path $desktop '字幕小隊.lnk'
$files = @('subtitle-crew.exe', 'scripts\screen_cards.py', 'scripts\cohere_asr.py', 'scripts\cohere_infer.py', 'scripts\cohere-model.json', 'LICENSE', 'logo.ico', 'vcruntime140.dll')
foreach ($file in $files) {
    $source = if ($file -eq 'vcruntime140.dll') { $runtime } else { $PSScriptRoot }
    if (!(Test-Path -LiteralPath "$source\$file" -PathType Leaf)) { throw "安裝包缺少 $file，請重新解壓縮。" }
}

function Confirm-FirstStart($program) {
    Write-Host '正在等待新版主視窗啟動，請勿關閉安裝視窗。'
    $process = Start-Process -FilePath $program -WorkingDirectory $homeDir -PassThru
    try {
        $stable = 0
        while (!$process.WaitForExit(500)) {
            $process.Refresh()
            if ($process.MainWindowHandle -and $process.MainWindowTitle -like '*字幕小隊*' -and $process.Responding) {
                if (++$stable -ge 3) { return }
            } else { $stable = 0 }
        }
        throw '新版在主視窗就緒前結束，已停止更新。'
    } finally { $process.Dispose() }
}

# Keep only installer-owned files in the rollback directory. Never move projects or caches.
$backup = New-Item -ItemType Directory -Path (Join-Path $base ([guid]::NewGuid().ToString()))
$moved = @{}
$installed = @()
$savedLink = Join-Path $backup.FullName 'previous.lnk'
$linkChanged = $false
try {
    if (Test-Link $shortcut) { throw '桌面捷徑是檔案系統連結，已停止更新。' }
    if ([IO.File]::Exists($shortcut)) { [IO.File]::Copy($shortcut, $savedLink) }
    foreach ($dir in Get-ChildItem -LiteralPath $base -Directory) {
        if ($dir.Name -notmatch '^[0-9a-f]{12}$' -or ($dir.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { continue }
        if ($dir.FullName -ne $homeDir -and !(Test-Path -LiteralPath "$($dir.FullName)\subtitle-crew.exe" -PathType Leaf)) { continue }
        if (Test-Link "$($dir.FullName)\scripts") { throw "舊版腳本目錄為連結，已停止更新。" }
        foreach ($file in $files) {
            $old = Join-Path $dir.FullName $file
            if (Test-Path -LiteralPath $old -PathType Leaf) {
                $saved = Join-Path $backup.FullName ([guid]::NewGuid().ToString())
                [IO.File]::Move($old, $saved)
                $moved[$old] = $saved
            }
        }
    }
    if ($moved.Count) { Write-Host '已移除舊版程式，保留專案與共用工具。' }
    foreach ($file in $files) {
        $source = if ($file -eq 'vcruntime140.dll') { $runtime } else { $PSScriptRoot }
        [IO.File]::Copy("$source\$file", "$homeDir\$file")
        $installed += "$homeDir\$file"
    }
    $linkChanged = $true
    [CrewLink]::Save($shortcut, $exe, "$homeDir\logo.ico")
    if ($moved.Keys -like '*\subtitle-crew.exe') {
        if (!$TestInstall) { Confirm-FirstStart $exe }
    } elseif (!$TestInstall) {
        Start-Process -FilePath $exe -WorkingDirectory $homeDir
    }
} catch {
    foreach ($file in $installed) { [IO.File]::Delete($file) }
    foreach ($old in $moved.Keys) { [IO.File]::Move($moved[$old], $old) }
    if ($linkChanged) {
        if ([IO.File]::Exists($savedLink)) { [IO.File]::Copy($savedLink, $shortcut, $true) }
        else { [IO.File]::Delete($shortcut) }
    }
    [IO.File]::Delete($savedLink)
    [IO.Directory]::Delete($backup.FullName)
    if ($moved.Count) { Write-Host '已還原舊版程式與原桌面捷徑，專案資料保留。' }
    throw
}
Remove-Item -LiteralPath $backup.FullName -Recurse -Force -ErrorAction Continue
$legacy = Join-Path $desktop '字幕小隊.cmd'
if (Test-Path -LiteralPath $legacy -PathType Leaf) {
    $content = Get-Content -LiteralPath $legacy -Raw
    if ($content -match '^@echo off\r?\nstart "" /D "%LOCALAPPDATA%\\SubtitleCrew\\([0-9a-f]{12})" "%LOCALAPPDATA%\\SubtitleCrew\\\1\\subtitle-crew\.exe"\r?\n?$') {
        Remove-Item -LiteralPath $legacy
    }
}
