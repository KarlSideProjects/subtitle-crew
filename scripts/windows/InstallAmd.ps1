function Test-AmdCandidate($build, $productType, $adapters, $processors) {
    if ($build -lt 22000 -or $productType -ne 1) { return $false }
    # AMD ROCm 7.2.1 Windows compatibility matrices and Adrenalin 26.2.2 driver store version.
    $radeon = '\bRadeon\b.*\b(?:RX\s+(?:9070(?:\s+XT)?|9060\s+XT|7900\s+XTX|7700(?:\s+XT)?)|(?:AI\s+)?PRO\s+(?:R9700|W7900(?:\s+Dual\s+Slot)?))\s*$'
    $ryzen = '\bRyzen\s+AI\s+(?:Max\+?\s+(?:395|390|385)|9\s+(?:HX\s+(?:375|370|475|470)|365|465))\b'
    $apu = [bool]($processors -match $ryzen)
    foreach ($adapter in $adapters) {
        [version]$driver = $null
        if ($adapter.PNPDeviceID -notmatch '^PCI\\VEN_1002&' -or $adapter.ConfigManagerErrorCode -ne 0 -or
            ![version]::TryParse($adapter.DriverVersion, [ref]$driver) -or $driver -lt [version]'32.0.23027.2005') {
            continue
        }
        if ($adapter.Name -match $radeon -or
            ($apu -and $adapter.Name -match '\bRadeon\b.*\b(?:80[56]0S|8[6789]0M|Graphics)\b')) {
            return $true
        }
    }
    return $false
}

function Get-AmdCandidate($build) {
    if ($build -lt 22000 -or $env:HIP_VISIBLE_DEVICES -in '', '-1' -or
        $env:ROCR_VISIBLE_DEVICES -in '', '-1' -or $env:CUDA_VISIBLE_DEVICES -in '', '-1') { return $false }
    try {
        $windows = Get-CimInstance -ClassName Win32_OperatingSystem -OperationTimeoutSec 20
        if ($windows.ProductType -ne 1) { return $false }
        $adapters = Get-CimInstance -ClassName Win32_VideoController -OperationTimeoutSec 20
        $processors = (Get-CimInstance -ClassName Win32_Processor -OperationTimeoutSec 20).Name
        return (Test-AmdCandidate $build $windows.ProductType $adapters $processors)
    } catch {
        Write-Host '無法查詢 AMD 顯示卡，將沿用現有語音辨識工具。'
        return $false
    }
}

function Test-AmdRuntime($amdDir) {
    $probe = @'
import warnings
import torch, torchaudio
from torchaudio.functional import forced_align, merge_tokens
from transformers import AutoProcessor, AutoModelForSpeechSeq2Seq
from transformers.models.cohere_asr_v2.modeling_cohere_asr_v2 import CohereAsrV2ForConditionalGeneration
assert torch.version.hip and torch.__version__ == torchaudio.__version__
logits = torch.tensor([[[0., -9.], [-9., 0.], [0., -9.]]])
targets = torch.tensor([[1]], dtype=torch.int32)
with warnings.catch_warnings():
    warnings.filterwarnings('ignore', r'torchaudio\.functional\._alignment\.forced_align has been deprecated\.', UserWarning)
    alignment, _ = forced_align(logits, targets)
assert alignment.tolist() == [[0, 1, 0]]
for index in range(torch.cuda.device_count()):
    try:
        x = torch.ones((32, 32), device=f'cuda:{index}', dtype=torch.float16)
        if (x @ x).float().sum().item() == 32768:
            raise SystemExit(0)
    except RuntimeError:
        continue
raise SystemExit(1)
'@
    $previousPath, $previousFamily = $env:PATH, $env:ROCM_SDK_TARGET_FAMILY
    try {
        $cleanPath = ($previousPath -split ';' | Where-Object { $_ -notin $runtime,$bin }) -join ';'
        $env:PATH = "$amdDir;$cleanPath"
        # The packaged SDK uses custom. Its offload-arch launcher points to staging Python.
        $env:ROCM_SDK_TARGET_FAMILY = 'custom'
        Write-Host '正在檢查 AMD 加速工具…'
        try { Invoke-Tool 180 "$amdDir\python.exe" ('-I -B -X utf8 -c "' + $probe + '"') | Out-Host }
        catch [TimeoutException] { throw }
        catch { throw 'AMD GPU 或 Cohere 語音辨識工具驗證失敗' }
    } finally {
        $env:PATH, $env:ROCM_SDK_TARGET_FAMILY = $previousPath, $previousFamily
    }
}

function Install-AmdRuntime {
    Write-Host '偵測到相容的 AMD GPU，正在下載 ROCm 加速工具（約 2.25 GB）…'
    $package = Get-VerifiedArchive 'https://api.nuget.org/v3-flatcontainer/python/3.12.10/python.3.12.10.nupkg' '0eb85c2dfccccf1b17352de4c397f69194035b7d37149eacc16f1147d93de3b8'
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [IO.Compression.ZipFile]::ExtractToDirectory($package, "$work\py")
    $staged = "$work\py\tools"
    foreach ($dll in 'msvcp140.dll','msvcp140_1.dll','msvcp140_2.dll','msvcp140_atomic_wait.dll','vcruntime140.dll','vcruntime140_1.dll') {
        if (Test-Path -LiteralPath "$runtime\$dll" -PathType Leaf) {
            Copy-Item -LiteralPath "$runtime\$dll" -Destination $staged -Force
        }
    }
    $amdPython = "$staged\python.exe"
    & $amdPython -I -B -X utf8 -c 'import sys, pip, ssl; assert sys.version_info[:2] == (3, 12)'
    if ($LASTEXITCODE) { throw 'AMD GPU 的 Python 3.12 執行環境無法啟動' }
    Write-Host 'AMD GPU 的 Python 3.12 執行環境已就緒。'
    $portable = Get-Content -LiteralPath $asrLock | Where-Object {
        $_ -cmatch '^https://files\.pythonhosted\.org/' -and $_ -cnotmatch '-cp313-'
    }
    $pip = @('-I','-B','-X','utf8','-m','pip','--isolated','--disable-pip-version-check',
        'install','--progress-bar','off','--no-cache-dir','--no-index','--no-deps','--require-hashes','--no-warn-script-location')
    $portable | Where-Object { $_ -cmatch '/setuptools-' } |
        Set-Content -LiteralPath "$work\amd-build.lock" -Encoding ASCII
    & $amdPython @pip --only-binary=:all: -r "$work\amd-build.lock"
    if ($LASTEXITCODE) { throw 'AMD 語音工具的 Python 建置依賴安裝失敗' }
    @($portable) + @(Get-Content -LiteralPath $amdLock) |
        Set-Content -LiteralPath "$work\amd.lock" -Encoding ASCII
    $previousTemp, $previousTmp, $previousFamily = $env:TEMP, $env:TMP, $env:ROCM_SDK_TARGET_FAMILY
    try {
        # Keep generated SDK paths short and use the Windows wheel's pinned target family.
        $env:TEMP = $work
        $env:TMP = $work
        $env:ROCM_SDK_TARGET_FAMILY = 'custom'
        & $amdPython @pip --no-build-isolation --no-compile -r "$work\amd.lock"
        if ($LASTEXITCODE) { throw 'AMD ROCm 套件安裝失敗' }
    } finally {
        $env:TEMP, $env:TMP, $env:ROCM_SDK_TARGET_FAMILY = $previousTemp, $previousTmp, $previousFamily
    }
    $destination = "$drive\$id\amd"
    $previous = "$work\amd-backup"
    if (Test-Link "$homeDir\amd") { throw 'AMD 工具目錄不可使用連結' }
    if (Test-Path -LiteralPath $destination) {
        Move-Item -LiteralPath $destination -Destination $previous
    }
    try {
        Move-Item -LiteralPath $staged -Destination $destination
        # Probe the published path, including the Windows account name.
        Test-AmdRuntime "$homeDir\amd"
        Set-Content -LiteralPath "$destination\ready" -Value $amdFingerprint -Encoding ASCII
        Write-Host 'AMD ROCm GPU 加速已就緒。'
    } catch {
        if (Test-Path -LiteralPath $destination) {
            Move-Item -LiteralPath $destination -Destination "$work\amd-rejected"
        }
        if (Test-Path -LiteralPath $previous) {
            Move-Item -LiteralPath $previous -Destination $destination
        }
        throw
    }
}
