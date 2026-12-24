<#
.SYNOPSIS
Verify/install the reviewed native Windows ZIP into a stable per-user location.
.DESCRIPTION
Preflight creates one empty, delete-on-close LocalAppData probe to verify the
actual filesystem destination, including in dry runs. No installation or startup
changes occur before this check passes. Pin BOTH hashes from the reviewed package receipt,
not hashes computed from an unreviewed ZIP. Add -Apply only after all GUI owners
have exited through their tray Exit menu. The result is INSTALLED_NOT_STARTED;
start the installed Claudex.exe separately through Windows Explorer after
reviewing the receipt. Run this installer from a PowerShell opened independently
through Explorer, outside a Codex terminal or other packaged app's child process.

For an in-use installation, -StageForNextLaunch with -Apply atomically replaces
only the pinned executable, retaining the active process, registry and settings.
Supply the reviewed previous hash, process ID and UTC creation ticks. The new
build takes effect on the next process launch. Omit -Apply for a dry run.

No application/Explorer quit, kill, launch, reboot, preference-file change or
helper/service/task or registry modification is performed. The native app
reconciles its startup registration when launched in the normal user environment.
The existing startup preference is preserved. The two newest EXE backups are
retained; older ones are removed after a verified install.

This is NOT a substitute for a process-wide singleton in the application.
The currently reviewed native tray mutex only excludes a second tray icon.
.EXAMPLE
./tools/install-native-windows.ps1 -Package ./target/packages/Claudex-native-windows-x64.zip -ExpectedPackageSha256 <reviewed-zip-sha> -ExpectedExeSha256 <reviewed-exe-sha>
.EXAMPLE
./tools/install-native-windows.ps1 -Package ./target/packages/Claudex-native-windows-x64.zip -ExpectedPackageSha256 <reviewed-zip-sha> -ExpectedExeSha256 <reviewed-exe-sha> -Apply
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Package,
    [Parameter(Mandatory)][ValidatePattern('^[A-Fa-f0-9]{64}$')][string]$ExpectedPackageSha256,
    [Parameter(Mandatory)][ValidatePattern('^[A-Fa-f0-9]{64}$')][string]$ExpectedExeSha256,
    [string]$InstallDir = "$env:LOCALAPPDATA\Programs\Claudex\0.3.0-native",
    [switch]$StageForNextLaunch,
    [int]$ExpectedOwnerPid,
    [long]$ExpectedOwnerUtcTicks,
    [string]$ExpectedPreviousSha256,
    [switch]$Apply
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if ($env:OS -ne 'Windows_NT') { throw 'Windows only.' }

function Hash-File([string]$Path) { (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash }
function Normalize-FinalPath([string]$Path) {
    if ($Path.StartsWith('\\?\UNC\', [StringComparison]::OrdinalIgnoreCase)) {
        $Path = '\\' + $Path.Substring(8)
    } elseif ($Path.StartsWith('\\?\', [StringComparison]::OrdinalIgnoreCase)) {
        $Path = $Path.Substring(4)
    }
    [IO.Path]::GetFullPath($Path).TrimEnd('\')
}
function Assert-NormalLocalAppData {
    $normalRoot = Normalize-FinalPath (Join-Path ([Environment]::GetFolderPath('UserProfile')) 'AppData\Local')
    $requestedRoot = Normalize-FinalPath $env:LOCALAPPDATA
    if ($requestedRoot -ine $normalRoot) {
        throw "Refusing redirected LocalAppData '$requestedRoot'; expected '$normalRoot'. Open PowerShell through Windows Explorer, outside Codex, and rerun. No installation changes were made."
    }
    if (-not ('ClaudexInstaller.NativePath' -as [type])) {
        Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Text;
using Microsoft.Win32.SafeHandles;
namespace ClaudexInstaller {
    public static class NativePath {
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
        private static extern uint GetFinalPathNameByHandle(SafeFileHandle handle, StringBuilder path, uint length, uint flags);
        public static string Resolve(SafeFileHandle handle) {
            var path = new StringBuilder(512);
            uint length = GetFinalPathNameByHandle(handle, path, (uint)path.Capacity, 0);
            if (length == 0) throw new Win32Exception(Marshal.GetLastWin32Error());
            if (length >= path.Capacity) {
                path = new StringBuilder(checked((int)length + 1));
                length = GetFinalPathNameByHandle(handle, path, (uint)path.Capacity, 0);
                if (length == 0) throw new Win32Exception(Marshal.GetLastWin32Error());
                if (length >= path.Capacity) throw new InvalidOperationException("Final path changed during probe.");
            }
            return path.ToString();
        }
    }
}
'@
    }
    $probePath = Join-Path $requestedRoot ('.claudex-installer-probe-' + [guid]::NewGuid().ToString('N') + '.tmp')
    $probe = $null
    try {
        # CreateNew cannot overwrite an existing file. DeleteOnClose removes the
        # exact opened file even if MSIX redirects it to a different directory.
        $probe = [IO.FileStream]::new($probePath, [IO.FileMode]::CreateNew,
            [IO.FileAccess]::ReadWrite, [IO.FileShare]::None, 1, [IO.FileOptions]::DeleteOnClose)
        $actualPath = Normalize-FinalPath ([ClaudexInstaller.NativePath]::Resolve($probe.SafeFileHandle))
        if ($actualPath -ine $probePath) {
            throw "Refusing virtualized LocalAppData: the probe resolved to '$actualPath' instead of '$probePath'. Open PowerShell through Windows Explorer, outside Codex, and rerun. No installation changes were made."
        }
        return $normalRoot
    } finally {
        if ($null -ne $probe) { $probe.Dispose() }
    }
}
function Assert-NoReparse([string]$Path) {
    $cursor = $Path
    while ($cursor) {
        if (Test-Path -LiteralPath $cursor) {
            if ((Get-Item -LiteralPath $cursor -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
                throw "Refusing reparse point: $cursor"
            }
        }
        $cursor = [IO.Path]::GetDirectoryName($cursor)
    }
}
function App-Owners {
    # Exact GUI image names only; preserve ClaudexWorker/Input/relay/services.
    @(Get-CimInstance Win32_Process -ErrorAction Stop | Where-Object {
        $_.Name -in @('Claudex.exe', 'claudex-native-ui.exe', 'Cockdex.exe', 'cockdex-native-ui.exe', 'cockdex-preview.exe')
    } | Select-Object ProcessId, CreationDate, ExecutablePath, CommandLine)
}
function Remove-OldBackups {
    # Exact installer-made names only. A locked or missing file never fails an install.
    @(Get-ChildItem -LiteralPath $installPath -File -Filter '*.bak' | Where-Object {
        $_.Name -match '^Claudex\.[A-F0-9]{64}\.[a-f0-9]{32}\.bak$'
    } | Sort-Object LastWriteTimeUtc -Descending | Select-Object -Skip 2) |
        Remove-Item -Force -ErrorAction SilentlyContinue
}
function Assert-StagedOwner {
    $current = @(App-Owners)
    if ($current.Count -ne 1 -or $current[0].ProcessId -ne $ExpectedOwnerPid -or
        $current[0].ExecutablePath -ine $installed -or
        $ExpectedPreviousSha256 -notmatch '^[A-Fa-f0-9]{64}$' -or
        (Hash-File $installed) -ine $ExpectedPreviousSha256) {
        throw 'Next-launch update requires one pinned native owner and its reviewed on-disk build.'
    }
    $owner = Get-Process -Id $ExpectedOwnerPid -ErrorAction Stop
    if ($owner.Path -ine $installed -or $owner.StartTime.ToUniversalTime().Ticks -ne $ExpectedOwnerUtcTicks) {
        throw 'Native process identity changed.'
    }
}
$localAppDataRoot = Assert-NormalLocalAppData
$packagePath = (Resolve-Path -LiteralPath $Package).Path
$programRoot = [IO.Path]::GetFullPath((Join-Path $localAppDataRoot 'Programs\Claudex')).TrimEnd('\')
$installPath = [IO.Path]::GetFullPath($InstallDir).TrimEnd('\')
if (!$installPath.StartsWith($programRoot + '\', [StringComparison]::OrdinalIgnoreCase)) {
    throw "InstallDir must be a child of $programRoot"
}
$installed = Join-Path $installPath 'Claudex.exe'
Assert-NoReparse $installPath
if ((Hash-File $packagePath) -ine $ExpectedPackageSha256) { throw 'Package SHA256 mismatch.' }

$startupEnabled = $true
$prefsPath = Join-Path $localAppDataRoot 'Claudex/native-ui-preferences.txt'
# Before its first start the renamed app still has its settings in the old folder.
if (!(Test-Path -LiteralPath $prefsPath)) { $prefsPath = Join-Path $localAppDataRoot 'Cockdex/native-ui-preferences.txt' }
if (Test-Path -LiteralPath $prefsPath) {
    $prefs = @(Get-Content -LiteralPath $prefsPath)
    if ($prefs.Count -ge 2) { $startupEnabled = $prefs[1].Trim() -ne '0' }
}
$command = '"' + $installed + '" --background'
$owners = @(App-Owners)
$oldHash = if (Test-Path -LiteralPath $installed) { Hash-File $installed } else { $null }

Add-Type -AssemblyName System.IO.Compression.FileSystem
$archive = [IO.Compression.ZipFile]::OpenRead($packagePath)
$mutex = $null
$locked = $false
$stageDir = $null
$swapped = $false
$backup = $null
try {
    $entries = @($archive.Entries)
    if ($entries.Count -lt 1 -or $entries.Count -gt 3) { throw 'Unexpected ZIP entry count.' }
    $seen = @{}
    foreach ($entry in $entries) {
        if ($entry.FullName -cnotin @('Claudex.exe', 'README.md', 'LICENSE') -or $seen.ContainsKey($entry.FullName)) {
            throw "Unexpected or duplicate ZIP entry: $($entry.FullName)"
        }
        $seen[$entry.FullName] = $true
        if ($entry.Length -gt 157286400 -or $entry.Length -le 0) { throw 'Invalid package entry size.' }
    }
    $exe = $archive.GetEntry('Claudex.exe')
    if ($null -eq $exe) { throw 'Claudex.exe missing from package.' }
    $stream = $exe.Open()
    try { $exeHash = (Get-FileHash -InputStream $stream -Algorithm SHA256).Hash }
    finally { $stream.Dispose() }
    if ($exeHash -ine $ExpectedExeSha256) { throw 'Packaged EXE SHA256 mismatch.' }

    $plan = [ordered]@{
        mode = $(if ($Apply) { 'APPLY' } else { 'DRY_RUN' })
        package = $packagePath; package_sha256 = $ExpectedPackageSha256.ToUpperInvariant()
        exe_sha256 = $exeHash; previous_exe_sha256 = $oldHash; install_path = $installed
        local_app_data = $localAppDataRoot
        startup_enabled = $startupEnabled; startup_command = $command
        startup_policy = 'Installer does not write Run values. Native startup.rs reconciles startup on normal app launch.'
        launch_policy = 'Launch the installed app through Windows Explorer outside Codex; installer never launches it.'
        owners = $owners; apply_ready = ($owners.Count -eq 0)
        process_policy = 'Quit GUI owners through tray Exit first. No process termination or app launch.'
        singleton_limit = 'Installer mutex only. Existing native mutex guards tray, not the entire process.'
    }
    if ($StageForNextLaunch) {
        Assert-StagedOwner
        if ($oldHash -eq $exeHash) { throw 'The candidate is already installed.' }
        $plan['process_policy'] = 'Keep the verified running image. Replace the executable for the next launch only.'
        $plan['apply_ready'] = $true
        $plan['mode'] = $(if ($Apply) { 'NEXT_LAUNCH' } else { 'DRY_RUN_NEXT_LAUNCH' })
    }
    if (!$Apply) { $plan | ConvertTo-Json -Depth 8; return }
    if (!$StageForNextLaunch -and $owners.Count -gt 0) { throw 'GUI owner still running. Exit Claudex through its tray, then rerun.' }

    $mutex = [Threading.Mutex]::new($false, 'Local\Claudex.NativeUI.Install.v1')
    try { $locked = $mutex.WaitOne(0) } catch [Threading.AbandonedMutexException] { $locked = $true }
    if (!$locked) { throw 'Another native installer owns the install mutex.' }
    if ($StageForNextLaunch) { Assert-StagedOwner } elseif (@(App-Owners).Count -gt 0) { throw 'GUI owner appeared during preflight; no installation performed.' }
    Assert-NoReparse $installPath
    $null = New-Item -ItemType Directory -Path $installPath -Force
    $stageDir = Join-Path $installPath ('.install-stage-' + [guid]::NewGuid().ToString('N'))
    $null = New-Item -ItemType Directory -Path $stageDir
    foreach ($entry in $entries) {
        [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, (Join-Path $stageDir $entry.FullName), $false)
    }
    $stagedExe = Join-Path $stageDir 'Claudex.exe'
    if ((Hash-File $stagedExe) -ine $exeHash) { throw 'Staged EXE mismatch.' }
    if ($StageForNextLaunch) { Assert-StagedOwner } elseif (@(App-Owners).Count -gt 0) { throw 'GUI owner appeared before swap; no installation performed.' }
    if (Test-Path -LiteralPath $installed) {
        if ((Hash-File $installed) -ine $oldHash) { throw 'Installed EXE changed since preflight.' }
        $backup = Join-Path $installPath ('Claudex.' + $oldHash + '.' + [guid]::NewGuid().ToString('N') + '.bak')
        [IO.File]::Replace($stagedExe, $installed, $backup)
    } else { [IO.File]::Move($stagedExe, $installed) }
    $swapped = $true
    if ($StageForNextLaunch) {
        if ($null -eq $backup -or (Hash-File $installed) -ine $exeHash -or (Hash-File $backup) -ine $oldHash) {
            throw 'Next-launch executable or rollback copy failed verification.'
        }
        $plan['owners'] = @($owners | Select-Object ProcessId,CreationDate,ExecutablePath)
        $plan['status'] = 'INSTALLED_FOR_NEXT_LAUNCH'
        $plan['backup'] = $backup
        $plan['completed_at'] = [DateTimeOffset]::Now.ToString('o')
        $receipt = Join-Path $installPath ('install-' + [DateTime]::UtcNow.ToString('yyyyMMdd-HHmmss') + '.json')
        $plan | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $receipt -Encoding UTF8
        Remove-OldBackups
        $plan | ConvertTo-Json -Depth 8
        return
    }
    foreach ($doc in @('README.md', 'LICENSE')) {
        $path = Join-Path $stageDir $doc
        if (Test-Path -LiteralPath $path) { Copy-Item -LiteralPath $path -Destination (Join-Path $installPath $doc) }
    }
    if ((Hash-File $installed) -ine $exeHash) { throw 'Installed EXE readback mismatch.' }
    $plan['status'] = 'INSTALLED_NOT_STARTED'
    $plan['backup'] = $backup
    $plan['completed_at'] = [DateTimeOffset]::Now.ToString('o')
    $receipt = Join-Path $installPath ('install-' + [DateTime]::UtcNow.ToString('yyyyMMdd-HHmmss') + '.json')
    $plan | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $receipt -Encoding UTF8
    Remove-OldBackups
    $plan | ConvertTo-Json -Depth 8
} catch {
    if ($swapped -and $null -ne $backup -and (Test-Path -LiteralPath $backup)) {
        [IO.File]::Replace($backup, $installed, $null)
    } elseif ($swapped -and $null -eq $oldHash) {
        # Only the exact newly installed file is eligible for removal.
        if ((Hash-File $installed) -ieq $ExpectedExeSha256) { Remove-Item -LiteralPath $installed }
    }
    throw
} finally {
    $archive.Dispose()
    if ($null -ne $stageDir -and (Test-Path -LiteralPath $stageDir)) {
        foreach ($name in @('Claudex.exe', 'README.md', 'LICENSE')) {
            $path = Join-Path $stageDir $name
            if (Test-Path -LiteralPath $path) { Remove-Item -LiteralPath $path }
        }
        Remove-Item -LiteralPath $stageDir
    }
    if ($locked) { $mutex.ReleaseMutex() }
    if ($null -ne $mutex) { $mutex.Dispose() }
}
