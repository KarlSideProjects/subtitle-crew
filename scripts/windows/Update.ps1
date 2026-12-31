#requires -Version 5.1
param(
    [int]$FromProcess,
    [string]$Sha256,
    [switch]$TestInstall
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
# The app reads this output as UTF-8 to show progress in its own window.
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$ownedDirectory = $false
$stage = $null
$archive = $null
$exitCode = 1

try {
    $directory = Get-Item -LiteralPath $PSScriptRoot
    if ($directory.Name -notmatch '^subtitle-crew-update-[a-zA-Z0-9-]+$' -or
        $directory.Parent.FullName.TrimEnd([char[]]'\/') -ne [IO.Path]::GetTempPath().TrimEnd([char[]]'\/') -or
        ($directory.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw '更新暫存目錄不符。'
    }
    # Built here, because a path from the caller may use short names such as RUNNER~1.
    $ZipPath = Join-Path $directory.FullName 'SubtitleCrew-Windows-x64.zip'
    $zipItem = Get-Item -LiteralPath $ZipPath
    if ($zipItem.PSIsContainer -or ($zipItem.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw '更新檔案格式不符。'
    }
    $ownedDirectory = $true
    if ($FromProcess -le 0 -or $Sha256 -cnotmatch '^[0-9a-f]{64}$') { throw '更新參數不符。' }

    Write-Host '正在核對更新檔…'
    # Hold a read-only handle through extraction so the verified ZIP cannot change.
    $archive = [IO.File]::Open($ZipPath, 'Open', 'Read', 'Read')
    if ((Get-FileHash -InputStream $archive -Algorithm SHA256).Hash -ne $Sha256) { throw '更新檔案雜湊不符。' }
    Write-Host '正在解壓縮更新檔…'
    $stage = New-Item -ItemType Directory -Path (Join-Path $directory.FullName ([guid]::NewGuid().ToString('N')))
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [IO.Compression.ZipFile]::ExtractToDirectory($ZipPath, $stage.FullName)
    $installer = Join-Path $stage.FullName 'Install.ps1'
    if (!(Test-Path -LiteralPath $installer -PathType Leaf)) { throw '更新檔缺少安裝程式。' }
    $options = @('-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', $installer, '-FromProcess', $FromProcess)
    if ($TestInstall) { $options += '-TestInstall' }
    & "$PSHOME\powershell.exe" @options
    $exitCode = $LASTEXITCODE
    if ($exitCode) { throw '安裝失敗。' }
} catch {
    $exitCode = 1
    Write-Host "安裝未完成：$($_.Exception.Message)"
} finally {
    if ($archive) { $archive.Dispose() }
    if ($stage) { Remove-Item -LiteralPath $stage.FullName -Recurse -Force -ErrorAction SilentlyContinue }
    if ($ownedDirectory) {
        Remove-Item -LiteralPath $ZipPath, $PSCommandPath -Force -ErrorAction SilentlyContinue
        try { [IO.Directory]::Delete($directory.FullName) } catch {}
    }
}
exit $exitCode
