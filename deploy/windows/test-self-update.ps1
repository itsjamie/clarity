# Runs without a Windows registry, an installation or a network connection.
# The desktop test also embeds this after the real helper on Windows.
$ErrorActionPreference = 'Stop'
if (!(Get-Command Install-ClarityUpdate -CommandType Function -ErrorAction SilentlyContinue)) {
    . (Join-Path $PSScriptRoot '../../crates/clarity-desktop/src/updates/windows/install.ps1')
}

function Get-Process($Id) {
    if ($Id -ne 1234) { throw 'Wrong process' }
    if ($scenario -eq 'exited') { return }
    $process = [PSCustomObject]@{}
    Add-Member -InputObject $process -MemberType ScriptMethod -Name WaitForExit -Value {
        param($limit)
        if ($limit -ne 60000) { throw 'Missing timeout' }
        $script:events += 'wait '
        return $scenario -ne 'busy'
    }
    return $process
}

function Get-ItemPropertyValue($LiteralPath, $Name) {
    if ($LiteralPath -ceq 'HKCU:\Software\ClarityShare\Installations\ClarityShare.Desktop.Development' -and $Name -ceq 'Bin') {
        if ($scenario -eq 'moved') { return 'other' }
        return $env:CLARITY_UPDATE_BIN
    }
    if ($LiteralPath -ceq 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\ClarityShare.Desktop.Development_is1' -and $Name -ceq 'DisplayVersion') {
        return $script:registered
    }
    throw 'Unexpected registry access'
}

function Start-Process($FilePath, $ArgumentList, $WorkingDirectory, [switch]$Wait, [switch]$PassThru) {
    if ($FilePath -ceq $env:CLARITY_UPDATE_FILE) {
        if (!$Wait -or !$PassThru -or $ArgumentList -cne '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /NOCLOSEAPPLICATIONS') {
            throw 'Unexpected Setup arguments'
        }
        $script:events += 'setup '
        if ($scenario -eq 'error') { return @{ ExitCode = 7 } }
        if ($scenario -ne 'stale') { $script:registered = '0.1.0.40' }
        return @{ ExitCode = 0 }
    }
    $bin = $env:CLARITY_UPDATE_BIN
    if ($FilePath -cne [IO.Path]::Combine($bin, 'clarity-launcher.exe') -or $WorkingDirectory -cne $bin -or $Wait -or $ArgumentList) {
        throw 'Unexpected launcher or arguments'
    }
    $script:events += 'launch'
}

function Test-Update($scenario, $expected, $failure) {
    $env:CLARITY_UPDATE_PARENT = '1234'
    $env:CLARITY_UPDATE_ID = 'ClarityShare.Desktop.Development'
    $env:CLARITY_UPDATE_BIN = 'C:\Users\A&B [1]\Clarity Share (Development)\bin'
    $env:CLARITY_UPDATE_FROM = '0.1.0.39'
    $env:CLARITY_UPDATE_TO = '0.1.0.40'
    $script:registered = '0.1.0.39'
    $script:events = ''
    $path = [IO.Path]::GetTempFileName()
    try {
        $env:CLARITY_UPDATE_FILE = $path
        [IO.File]::WriteAllText($path, 'verified')
        $env:CLARITY_UPDATE_SHA256 = (Get-FileHash -LiteralPath $path).Hash.ToLowerInvariant()
        if ($scenario -eq 'tampered') { [IO.File]::WriteAllText($path, 'replaced') }
        if ($scenario -eq 'newer') { $script:registered = '0.1.0.41' }
        if ($scenario -eq 'downgrade') { $env:CLARITY_UPDATE_TO = '0.1.0.38' }
        $reason = $null
        try { Install-ClarityUpdate } catch { $reason = $_.Exception.Message }
        if ($reason -cne $failure -or $script:events -cne $expected -or [IO.File]::Exists($path)) {
            throw ('Failed ' + $scenario + ' with events [' + $script:events + '] ' + $reason)
        }
    } finally {
        [IO.File]::Delete($path)
    }
}

Test-Update 'busy' 'wait ' 'Clarity Share is still running.'
Test-Update 'moved' 'wait ' 'The installed version or location has changed.'
Test-Update 'newer' 'wait ' 'The installed version or location has changed.'
Test-Update 'downgrade' 'wait ' 'The installed version or location has changed.'
Test-Update 'tampered' 'wait ' 'The downloaded installer has changed.'
Test-Update 'error' 'wait setup ' 'Setup exited with code 7.'
Test-Update 'stale' 'wait setup ' 'Setup did not register the expected version.'
Test-Update 'success' 'wait setup launch' $null
Test-Update 'exited' 'setup launch' $null
