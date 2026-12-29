#requires -Version 5.1
$ErrorActionPreference = 'Stop'
if ($PSVersionTable.PSEdition -ne 'Desktop') { throw '請使用 Windows PowerShell 5.1。' }

Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;

public static class GuiSmokeNative {
    [StructLayout(LayoutKind.Sequential)]
    struct Rect { public int Left, Top, Right, Bottom; }

    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] static extern uint GetDpiForWindow(IntPtr window);
    [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll", SetLastError = true)] static extern bool GetWindowRect(IntPtr window, out Rect rect);
    [DllImport("user32.dll", SetLastError = true)] static extern bool GetClientRect(IntPtr window, out Rect rect);
    [DllImport("user32.dll", SetLastError = true)] static extern bool SetWindowPos(IntPtr window, IntPtr after, int x, int y, int width, int height, uint flags);
    [DllImport("user32.dll", SetLastError = true)] static extern bool PostMessageW(IntPtr window, uint message, IntPtr wParam, IntPtr lParam);
    [DllImport("kernel32.dll")] public static extern uint SetErrorMode(uint mode);

    public static bool SizeClient(IntPtr window, int width, int height) {
        IntPtr oldContext = SetThreadDpiAwarenessContext(new IntPtr(-4));
        try {
            Rect outer, client;
            if (!GetWindowRect(window, out outer) || !GetClientRect(window, out client))
                throw new Win32Exception();
            uint dpi = GetDpiForWindow(window);
            int dx = (int)Math.Round(width * dpi / 96.0) - client.Right;
            int dy = (int)Math.Round(height * dpi / 96.0) - client.Bottom;
            if (dx == 0 && dy == 0) return false;
            const uint noMoveNoZOrderNoActivate = 0x16;
            if (!SetWindowPos(window, IntPtr.Zero, 0, 0, outer.Right - outer.Left + dx,
                    outer.Bottom - outer.Top + dy, noMoveNoZOrderNoActivate))
                throw new Win32Exception();
            return true;
        } finally {
            SetThreadDpiAwarenessContext(oldContext);
        }
    }

    public static void Click(IntPtr window, int x, int y) {
        uint dpi = GetDpiForWindow(window);
        int px = (int)Math.Round(x * dpi / 96.0);
        int py = (int)Math.Round(y * dpi / 96.0);
        int position = px | (py << 16);
        Post(window, 0x0200, 0, position); // WM_MOUSEMOVE
        Post(window, 0x0201, 1, position); // WM_LBUTTONDOWN
        Post(window, 0x0202, 0, position); // WM_LBUTTONUP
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
            $condition = [Windows.Automation.AndCondition]::new(
                [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::NameProperty, $Title),
                [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::ProcessIdProperty, [int]$child.ProcessId)
            )
            $dialog = [Windows.Automation.AutomationElement]::RootElement.FindFirst('Children', $condition)
            if ($dialog -and !$dialog.Current.IsOffscreen) { return $dialog }
        }
    }
}

function Find-Control($Dialog, $Property, [string]$Value) {
    Wait-Gui $Value {
        $Dialog.FindFirst('Descendants', [Windows.Automation.PropertyCondition]::new($Property, $Value))
    }
}

function Invoke-Button($Dialog, $Property, [string]$Value) {
    $button = Find-Control $Dialog $Property $Value
    $button.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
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

    $work = New-Item -ItemType Directory -Path (Join-Path $env:TEMP "subtitle-crew-gui-$([guid]::NewGuid())")
    $log = Join-Path $work.FullName 'app.log'
    $subtitle = Join-Path $work.FullName '原生 測試.srt'
    [IO.File]::WriteAllText($subtitle, "1`n00:00:00,100 --> 00:00:01,000`nFirst synthetic cue.`n`n2`n00:00:01,200 --> 00:00:02,300`nSecond synthetic cue.`n", [Text.UTF8Encoding]::new($false))
    $sourceHash = (Get-FileHash -LiteralPath $subtitle).Hash
    $testEnv = @{
        LOCALAPPDATA = $work.FullName
        SUBTRANS_JOURNEY_SMOKE = '1'
        SUBTRANS_WINDOWS_GUI_SMOKE = '1'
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
    $homeEvent = 'SMOKE_JOURNEY home'
    Wait-AppEvent $homeEvent
    $oldHomeCount = @(Get-Content -LiteralPath $log | Where-Object { $_ -ceq $homeEvent }).Count
    if ([GuiSmokeNative]::SizeClient($main, 1200, 760)) { Wait-AppEvent $homeEvent ($oldHomeCount + 1) }
    # 首頁座標與桌面驗收共用 1200×760 客戶區配置。
    [GuiSmokeNative]::Click($main, 200, 538)
    $picker = Wait-Dialog '選擇影片或字幕檔'
    $automationId = [Windows.Automation.AutomationElement]::AutomationIdProperty
    $filename = Find-Control $picker $automationId '1148'
    $filename.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).SetValue($subtitle)
    Invoke-Button $picker $automationId '1'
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
