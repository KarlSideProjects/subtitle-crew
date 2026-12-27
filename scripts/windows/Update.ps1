#requires -Version 5.1
param(
    [int]$OldProcessId,
    [string]$ZipPath,
    [string]$Sha256,
    [string]$OldExe,
    [switch]$TestInstall
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$ownedDirectory = $false
$stage = $null
$archive = $null
$failed = $false

try {
    $directory = Get-Item -LiteralPath $PSScriptRoot
    if ($directory.Name -notmatch '^subtitle-crew-update-[a-zA-Z0-9-]+$' -or
        $directory.Parent.FullName.TrimEnd([char[]]'\/') -ne [IO.Path]::GetTempPath().TrimEnd([char[]]'\/') -or
        ($directory.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw '更新暫存目錄不符。'
    }
    if ($ZipPath -ne (Join-Path $directory.FullName 'SubtitleCrew-Windows-x64.zip')) {
        throw '更新檔案位置不符。'
    }
    $zipItem = Get-Item -LiteralPath $ZipPath
    if ($zipItem.PSIsContainer -or ($zipItem.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw '更新檔案格式不符。'
    }
    $ownedDirectory = $true

    Write-Host '正在更新字幕小隊，請勿關閉這個視窗。'
    if ($OldProcessId -le 0 -or $Sha256 -cnotmatch '^[0-9a-f]{64}$') { throw '更新參數不符。' }
    $OldExe = [IO.Path]::GetFullPath($OldExe)
    $app = Get-Process -Id $OldProcessId -ErrorAction SilentlyContinue
    if ($app) {
        try {
            $null = $app.Handle
            if (!$app.HasExited -and ($app.Path -ne $OldExe -or !$app.WaitForExit(30000))) {
                throw '舊版尚未關閉。'
            }
        } catch {
            if (!$app.HasExited) { throw }
        } finally { $app.Dispose() }
    }

    # Hold a read-only handle through extraction so the verified ZIP cannot change.
    $archive = [IO.File]::Open($ZipPath, 'Open', 'Read', 'Read')
    if ((Get-FileHash -InputStream $archive -Algorithm SHA256).Hash -ne $Sha256) { throw '更新檔案雜湊不符。' }
    $stage = New-Item -ItemType Directory -Path (Join-Path $directory.FullName ([guid]::NewGuid().ToString('N')))
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [IO.Compression.ZipFile]::ExtractToDirectory($ZipPath, $stage.FullName)
    $installer = Join-Path $stage.FullName 'Install.ps1'
    if (!(Test-Path -LiteralPath $installer -PathType Leaf)) { throw '更新檔缺少安裝程式。' }
    $installArgs = '-NoProfile -ExecutionPolicy Bypass -File "' + $installer + '"'
    if ($TestInstall) { $installArgs += ' -TestInstall' }
    $install = Start-Process -FilePath "$PSHOME\powershell.exe" -ArgumentList $installArgs -NoNewWindow -PassThru
    $null = $install.Handle
    $install.WaitForExit()
    if ($install.ExitCode -ne 0) { throw '安裝失敗。' }
} catch {
    $failed = $true
} finally {
    if ($archive) { $archive.Dispose() }
    if ($stage) { Remove-Item -LiteralPath $stage.FullName -Recurse -Force -ErrorAction SilentlyContinue }
    if ($ownedDirectory) {
        Remove-Item -LiteralPath $ZipPath, $PSCommandPath -Force -ErrorAction SilentlyContinue
        try { [IO.Directory]::Delete($directory.FullName) } catch {}
    }
}

if ($failed) {
    $message = '更新未完成。請關閉其他字幕小隊視窗，再從原本的捷徑或程式重新開啟。'
    if ($TestInstall) {
        Write-Host $message
    } else {
        Add-Type -AssemblyName System.Windows.Forms
        if (Test-Path -LiteralPath $OldExe -PathType Leaf) {
            $choice = [Windows.Forms.MessageBox]::Show('更新未完成。要重新開啟原本的字幕小隊嗎？', '字幕小隊', 'YesNo', 'Warning')
            if ($choice -eq 'Yes') {
                try {
                    Start-Process -FilePath $OldExe -WorkingDirectory (Split-Path -LiteralPath $OldExe)
                } catch {
                    $null = [Windows.Forms.MessageBox]::Show($message, '字幕小隊', 'OK', 'Warning')
                }
            }
        } else {
            $null = [Windows.Forms.MessageBox]::Show($message, '字幕小隊', 'OK', 'Warning')
        }
    }
    exit 1
}
