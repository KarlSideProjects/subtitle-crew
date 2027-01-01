#requires -Version 5.1
$ErrorActionPreference = 'Stop'
if ($PSVersionTable.PSEdition -ne 'Desktop') { throw '請使用 Windows PowerShell 5.1。' }

Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;

public static class GuiSmokeNative {
    delegate bool WindowCallback(IntPtr hwnd, IntPtr data);
    [DllImport("user32.dll")] static extern bool EnumWindows(WindowCallback callback, IntPtr data);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint processId);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr window, System.Text.StringBuilder text, int count);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] static extern IntPtr GetClassLongPtrW(IntPtr window, int index);
    [DllImport("user32.dll", SetLastError = true)] static extern bool PostMessageW(IntPtr window, uint message, IntPtr wParam, IntPtr lParam);
    [DllImport("kernel32.dll")] public static extern uint SetErrorMode(uint mode);

    public static bool HasWindowIcon(IntPtr window) { return GetClassLongPtrW(window, -14) != IntPtr.Zero; } // GCLP_HICON

    public static IntPtr FindDialog(uint pid, string title) {
        IntPtr found = IntPtr.Zero;
        EnumWindows(delegate(IntPtr w, IntPtr unused) {
            uint owner;
            GetWindowThreadProcessId(w, out owner);
            if (owner != pid || !IsWindowVisible(w)) return true;
            var text = new System.Text.StringBuilder(256);
            GetWindowText(w, text, text.Capacity);
            if (text.ToString() != title) return true;
            found = w;
            return false;
        }, IntPtr.Zero);
        return found;
    }

    public static void AcceptFile(IntPtr window) { Post(window, 0x0111, 1, 0); } // WM_COMMAND IDOK
    public static void PressSpace(IntPtr button) {
        if (button == IntPtr.Zero || !IsWindowVisible(button))
            throw new InvalidOperationException("No visible button window");
        Post(button, 0x0100, 0x20, 0x00390001); // WM_KEYDOWN VK_SPACE
        Post(button, 0x0101, 0x20, unchecked((int)0xC0390001)); // WM_KEYUP
    }
    public static void Close(IntPtr window) { Post(window, 0x0010, 0, 0); } // WM_CLOSE

    static void Post(IntPtr window, uint message, int wParam, int lParam) {
        if (!PostMessageW(window, message, new IntPtr(wParam), new IntPtr(lParam)))
            throw new Win32Exception();
    }
}
'@

function Wait-Gui([string]$Description, [scriptblock]$Check) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while ($timer.Elapsed.TotalSeconds -lt 25) {
        $app.Refresh()
        if ($app.HasExited) { throw "等候 $Description 時視窗已退出（$($app.ExitCode)）。" }
        $found = & $Check
        if ($found) { return $found }
        Start-Sleep -Milliseconds 150
    }
    throw "逾時，未看到 $Description。"
}

function Wait-AppEvent([string]$Marker, [int]$Count = 1) {
    $null = Wait-Gui $Marker { @(Get-Content -LiteralPath $log | Where-Object { $_ -ceq $Marker }).Count -ge $Count }
}

function Assert-Events([string[]]$Lines) {
    $events = $Lines | Where-Object { $_ -cmatch '^(SMOKE_FILE_LOADED|SMOKE_WINDOWS_[A-Z_]+)$' }
    $expected = @(
        'SMOKE_WINDOWS_PICKER'
        'SMOKE_FILE_LOADED'
        'SMOKE_WINDOWS_DIRTY'
        'SMOKE_WINDOWS_CLOSE_REQUESTED'
        'SMOKE_WINDOWS_CLOSE_CANCELLED'
        'SMOKE_WINDOWS_CLOSE_REQUESTED'
        'SMOKE_WINDOWS_CLOSE_CONFIRMED'
    )
    if (($events -join ', ') -cne ($expected -join ', ')) {
        throw "視窗事件缺漏或順序有誤。實際事件 $($events -join ', ')。"
    }
}

function Get-DialogProcesses {
    Get-CimInstance Win32_Process -Filter "ParentProcessId = $($app.Id) AND Name = 'powershell.exe'"
}

function Wait-Dialog([string]$Title) {
    Wait-Gui $Title {
        foreach ($child in Get-DialogProcesses) {
            $handle = [GuiSmokeNative]::FindDialog($child.ProcessId, $Title)
            if ($handle -ne [IntPtr]::Zero) { return $handle }
        }
    }
}

function Find-Control($Dialog, $Property, [string]$Value) {
    Wait-Gui $Value {
        $Dialog.FindFirst('Descendants', [Windows.Automation.PropertyCondition]::new($Property, $Value))
    }
}

function Invoke-Button($Dialog, $Property, [string]$Value) {
    $root = [Windows.Automation.AutomationElement]::FromHandle($Dialog)
    $button = Find-Control $root $Property $Value
    # The hosted WinForms provider exposes the native control but no InvokePattern.
    [GuiSmokeNative]::PressSpace([IntPtr]$button.Current.NativeWindowHandle)
}

Push-Location (Join-Path $PSScriptRoot '../..')
$work = $null
$app = $null
$previousEnv = @{}
$previousMode = [GuiSmokeNative]::SetErrorMode(0x8003)
try {
    if ($env:GITHUB_SHA -and ((git rev-parse HEAD) -ne $env:GITHUB_SHA -or $LASTEXITCODE)) {
        throw '驗收程式的原始碼與本次提交不符。'
    }
    $exe = @(cargo test --locked --bin subtitle-crew --no-run --message-format=json-render-diagnostics | ForEach-Object {
        $item = ConvertFrom-Json -InputObject $_
        if ($item.reason -eq 'compiler-artifact' -and $item.target.name -eq 'subtitle-crew' -and $item.profile.test -and $item.executable) {
            $item.executable
        }
    })
    if ($LASTEXITCODE -or $exe.Count -ne 1 -or !(Test-Path -LiteralPath $exe[0] -PathType Leaf)) {
        throw '開發版測試程式建置失敗。'
    }
    # This is a GUI executable, so the call operator would return before the tests end.
    $watchLog = Join-Path $env:TEMP "subtitle-crew-watch-$([guid]::NewGuid()).log"
    $watch = Start-Process -FilePath $exe[0] -ArgumentList 'update_install:: --test-threads 1' -PassThru `
        -RedirectStandardOutput $watchLog -RedirectStandardError "$watchLog.err"
    $null = $watch.Handle
    $ended = $watch.WaitForExit(300000)
    if (!$ended) { & "$env:SystemRoot\System32\taskkill.exe" /F /T /PID $watch.Id | Out-Null }
    $watchOutput = Get-Content -LiteralPath $watchLog, "$watchLog.err" -Encoding UTF8
    $watchOutput | Write-Host
    Remove-Item -LiteralPath $watchLog, "$watchLog.err" -ErrorAction SilentlyContinue
    if (!$ended -or $watch.ExitCode -ne 0 -or !($watchOutput -match '^test result: ok\. [1-9]')) { throw '更新看門狗測試失敗。' }

    $work = New-Item -ItemType Directory -Path (Join-Path $env:TEMP "subtitle-crew-gui-$([guid]::NewGuid())")
    $log = Join-Path $work.FullName 'app.log'
    $subtitle = Join-Path $work.FullName '原生 測試.srt'
    [IO.File]::WriteAllText($subtitle, "1`n00:00:00,100 --> 00:00:01,000`nFirst synthetic cue.`n`n2`n00:00:01,200 --> 00:00:02,300`nSecond synthetic cue.`n", [Text.UTF8Encoding]::new($false))
    $sourceHash = (Get-FileHash -LiteralPath $subtitle).Hash
    $testEnv = @{
        LOCALAPPDATA = $work.FullName
        SUBTRANS_JOURNEY_SMOKE = '1'
        SUBTRANS_WINDOWS_GUI_SMOKE = '1'
        SUBTRANS_WINDOWS_GUI_FILE = $subtitle
        SUBTRANS_SMOKE_ENDPOINT = 'http://127.0.0.1:12345/v1/chat/completions'
    }
    foreach ($name in $testEnv.Keys) {
        $previousEnv[$name] = [Environment]::GetEnvironmentVariable($name)
        [Environment]::SetEnvironmentVariable($name, $testEnv[$name])
    }
    $app = Start-Process -FilePath $exe[0] -ArgumentList 'gui_tests::gui_smoke --ignored --exact --nocapture' `
        -PassThru -RedirectStandardError $log -RedirectStandardOutput (Join-Path $work.FullName 'test.log')
    $null = $app.Handle
    $main = Wait-Gui '字幕小隊主視窗' {
        if ($app.MainWindowTitle -ceq '字幕小隊' -and [GuiSmokeNative]::IsWindowVisible($app.MainWindowHandle)) {
            $app.MainWindowHandle
        }
    }
    if (![GuiSmokeNative]::HasWindowIcon($main)) { throw '主視窗未載入 Windows 圖示。' }
    $homeEvent = 'SMOKE_JOURNEY home'
    Wait-AppEvent $homeEvent
    Wait-AppEvent 'SMOKE_WINDOWS_PICKER'
    $picker = Wait-Dialog '選擇影片、音訊或字幕檔'
    [GuiSmokeNative]::AcceptFile($picker)
    Wait-AppEvent 'SMOKE_FILE_LOADED'
    Wait-AppEvent 'SMOKE_WINDOWS_DIRTY'
    Wait-AppEvent 'SMOKE_JOURNEY ready'

    [GuiSmokeNative]::Close($main)
    Wait-AppEvent 'SMOKE_WINDOWS_CLOSE_REQUESTED'
    $confirm = Wait-Dialog '尚未儲存的變更'
    $automationName = [Windows.Automation.AutomationElement]::NameProperty
    Invoke-Button $confirm $automationName '取消'
    Wait-AppEvent 'SMOKE_WINDOWS_CLOSE_CANCELLED'
    if (![GuiSmokeNative]::IsWindowVisible($main)) { throw '取消後主視窗消失。' }

    [GuiSmokeNative]::Close($main)
    Wait-AppEvent 'SMOKE_WINDOWS_CLOSE_REQUESTED' 2
    $confirm = Wait-Dialog '尚未儲存的變更'
    Invoke-Button $confirm $automationName '捨棄變更並關閉'
    if (!$app.WaitForExit(25000) -or $app.ExitCode -ne 0 -or [GuiSmokeNative]::IsWindowVisible($main)) {
        throw '明確捨棄變更後，主視窗未正常結束。'
    }
    $app.WaitForExit()
    Assert-Events (Get-Content -LiteralPath $log)
    if ((Get-FileHash -LiteralPath $subtitle).Hash -ne $sourceHash) { throw '合成原始字幕已更動。' }
    Write-Host '通過原生關閉、未儲存取消，以及選檔後載入。'
} catch {
    if ($work -and (Test-Path -LiteralPath $log)) { Get-Content -LiteralPath $log -Tail 40 | Write-Host }
    throw
} finally {
    if ($app) {
        Get-DialogProcesses | ForEach-Object { Stop-Process -Id $_.ProcessId -ErrorAction SilentlyContinue }
        if (!$app.HasExited) { $app.Kill(); [void]$app.WaitForExit(5000) }
        $app.Dispose()
    }
    foreach ($name in $previousEnv.Keys) { [Environment]::SetEnvironmentVariable($name, $previousEnv[$name]) }
    [void][GuiSmokeNative]::SetErrorMode($previousMode)
    if ($work) { Remove-Item -LiteralPath $work.FullName -Recurse -Force }
    Pop-Location
}
