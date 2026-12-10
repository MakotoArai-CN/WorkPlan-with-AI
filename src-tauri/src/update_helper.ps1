# Runs in a separate, non-elevated process, surviving the application's exit.
# $config is supplied as base64 JSON by the native, verified-download handler.
$ErrorActionPreference = 'Stop'
$parent = $null
$installer = $null
$packageLock = $null
$repairLock = $null
$launched = $false
function Write-Status($state, $message, $code) {
    $record = @{id=$config.id;version=$config.version;state=$state;message=$message;code=$code;reported=$false;package=$config.package}
    $json = ConvertTo-Json -Compress -InputObject $record
    $temporary = $config.status + '.tmp'
    [IO.File]::WriteAllText($temporary, $json, (New-Object Text.UTF8Encoding($false)))
    if ([IO.File]::Exists($config.status)) { [IO.File]::Replace($temporary, $config.status, [NullString]::Value) }
    else { [IO.File]::Move($temporary, $config.status) }
}
function Open-VerifiedPackage($package) {
    $file = Get-Item -LiteralPath $package.package -Force
    if ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Update package has changed' }
    $stream = [IO.File]::Open($package.package, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
    # Get-FileHash is not available in every inbox PowerShell/module setup.
    # Hash the locked stream using .NET instead of depending on that cmdlet.
    try {
        if ($stream.Length -ne $package.size) { throw 'Update package has changed' }
        $algorithm = [Security.Cryptography.SHA256]::Create()
        try { $actualHash = [BitConverter]::ToString($algorithm.ComputeHash($stream)).Replace('-', '') }
        finally { $algorithm.Dispose() }
        if ($actualHash -ine $package.digest) { throw 'Update package SHA-256 verification failed' }
        return $stream
    } catch {
        $stream.Dispose()
        throw
    }
}
function Start-Installer($package) {
    $start = New-Object Diagnostics.ProcessStartInfo
    $start.FileName = $config.program
    $start.Arguments = $package.arguments
    $start.WorkingDirectory = [IO.Path]::GetDirectoryName($package.package)
    $start.UseShellExecute = $true
    if ($config.elevate) { $start.Verb = 'runas' }
    $process = New-Object Diagnostics.Process
    $process.StartInfo = $start
    if (-not $process.Start()) { throw 'Unable to start the update installer' }
    return $process
}
try {
    $parent = [Diagnostics.Process]::GetProcessById($config.parent)
    if ($parent.MainModule.FileName -ine $config.executable) { throw 'Update parent executable does not match' }
    $packageLock = Open-VerifiedPackage $config
    if ($config.repair) {
        if ($config.kind -ne 'msi') { throw 'Cache recovery requires a Windows Installer package' }
        $repairLock = Open-VerifiedPackage $config.repair
    }
    Write-Status 'starting' '' 0
    if ($repairLock) {
        $repair = Start-Installer $config.repair
        $launched = $true
        Write-Status 'started' '' 0
        $repair.WaitForExit()
        $repairCode = $repair.ExitCode
        $repair.Dispose()
        if ($repairCode -ne 0 -or -not $parent.WaitForExit(30000)) {
            if ($repairCode -eq 1602) { Write-Status 'canceled' 'MSI cache recovery canceled' $repairCode }
            elseif ($repairCode -eq 3010) { Write-Status 'failed' 'Restart Windows after MSI cache recovery, then retry the update' $repairCode }
            elseif ($repairCode -ne 0) { Write-Status 'failed' ('MSI cache recovery exited with code ' + $repairCode) $repairCode }
            else { Write-Status 'failed' 'WorkPlan did not close after MSI cache recovery; retry the update' 0 }
        } else {
            $installer = Start-Installer $config
        }
    } else {
        $installer = Start-Installer $config
    }
    if ($installer) {
        $launched = $true
        Write-Status 'started' '' 0
        $installer.WaitForExit()
        $code = $installer.ExitCode
        if ($code -eq 0 -or $code -eq 3010) {
            $actual = [Diagnostics.FileVersionInfo]::GetVersionInfo($config.executable).ProductVersion
            if ($actual -notmatch ('^' + [Regex]::Escape($config.version) + '(?:\.0)?(?:$|\s|[-+])')) { throw ('Installed application version does not match ' + $config.version) }
            Write-Status 'installed' '' $code
        }
        elseif ($code -eq 1602 -or ($config.kind -eq 'nsis' -and $code -eq 1)) { Write-Status 'canceled' 'Installation canceled' $code }
        else { Write-Status 'failed' ('Installer exited with code ' + $code) $code }
    }
} catch {
    $code = 0
    $cause = $_.Exception
    while ($cause.InnerException) { $cause = $cause.InnerException }
    if ($cause -is [ComponentModel.Win32Exception]) { $code = $cause.NativeErrorCode }
    $state = 'failed'
    if ($code -eq 1223) { $state = 'canceled' }
    Write-Status $state ([string]$cause.Message).Substring(0,[Math]::Min(600,([string]$cause.Message).Length)) $code
}
if ($packageLock) { $packageLock.Dispose() }
if ($repairLock) {
    $repairLock.Dispose()
    try {
        [IO.File]::Delete($config.repair.package)
        $directory = [IO.Path]::GetDirectoryName($config.repair.package)
        if ([IO.Path]::GetFileName($directory) -match '^msi-recovery-[0-9a-f]{32}$') {
            [IO.Directory]::Delete($directory)
        }
    } catch {}
}
# Launch from the helper's ordinary user token, including after a failed or
# canceled install. Do not pass AUTOLAUNCHAPP or NSIS /R to an elevated installer.
if ($parent -and $launched) {
    try {
        $alreadyExited = $parent.HasExited
        $deadline = [DateTime]::UtcNow.AddSeconds(30)
        while (-not $alreadyExited -and -not [IO.File]::Exists($config.ack) -and [DateTime]::UtcNow -lt $deadline) {
            Start-Sleep -Milliseconds 50
        }
        $acknowledged = $alreadyExited -or [IO.File]::Exists($config.ack)
        if ($acknowledged -and $parent.WaitForExit(30000) -and [IO.File]::Exists($config.executable)) {
            Start-Process -FilePath $config.executable -WorkingDirectory ([IO.Path]::GetDirectoryName($config.executable)) | Out-Null
        }
        if ([IO.File]::Exists($config.ack)) { [IO.File]::Delete($config.ack) }
    } catch {}
}
