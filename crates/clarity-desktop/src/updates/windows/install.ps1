# Embedded in clarity-gui and run from the Windows system directory. All
# variable input arrives as data, including paths containing shell syntax.
function Test-Installation($id, $bin, $version) {
    $key = 'HKCU:\Software\ClarityShare\Installations\' + $id
    $uninstall = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\' + $id + '_is1'
    return (Get-ItemPropertyValue -LiteralPath $key -Name Bin) -eq $bin -and
        (Get-ItemPropertyValue -LiteralPath $uninstall -Name DisplayVersion) -ceq $version
}

function Install-ClarityUpdate {
    $ErrorActionPreference = 'Stop'
    $setup = $env:CLARITY_UPDATE_FILE
    $bin = $env:CLARITY_UPDATE_BIN
    $id = $env:CLARITY_UPDATE_ID
    $from = $env:CLARITY_UPDATE_FROM
    $to = $env:CLARITY_UPDATE_TO
    $digest = $env:CLARITY_UPDATE_SHA256
    $parentId = [int]$env:CLARITY_UPDATE_PARENT
    $lock = $null
    try {
        $parent = Get-Process -Id $parentId -ErrorAction SilentlyContinue
        if ($parent -and !$parent.WaitForExit(60000)) { throw 'Clarity Share is still running.' }
        if (!(Test-Installation $id $bin $from) -or [version]$to -le [version]$from) {
            throw 'The installed version or location has changed.'
        }

        # Recheck the exact verified bytes and deny writes and replacement
        # through Setup completion, even if the file sat ready for hours.
        $lock = [IO.File]::Open($setup, 'Open', 'Read', 'Read')
        if ((Get-FileHash -InputStream $lock -Algorithm SHA256).Hash -ne $digest) {
            throw 'The downloaded installer has changed.'
        }
        $options = '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /NOCLOSEAPPLICATIONS'
        $installer = Start-Process -FilePath $setup -ArgumentList $options -Wait -PassThru
        if ($installer.ExitCode -ne 0) { throw ('Setup exited with code ' + $installer.ExitCode + '.') }
        if (!(Test-Installation $id $bin $to)) { throw 'Setup did not register the expected version.' }

        Start-Process -FilePath ([IO.Path]::Combine($bin, 'clarity-launcher.exe')) -WorkingDirectory $bin
    } finally {
        if ($lock) { $lock.Dispose() }
        Remove-Item -LiteralPath $setup -Force -ErrorAction SilentlyContinue
    }
}

# The app has already exited. Report failures without starting the launcher.
function Start-ClarityUpdate {
    try {
        Install-ClarityUpdate
    } catch {
        Add-Type -AssemblyName System.Windows.Forms
        [void][System.Windows.Forms.MessageBox]::Show(
            ('Could not finish updating Clarity Share. ' + $_.Exception.Message +
             ' Reopen Clarity Share or run the installer from GitHub Releases.'),
            'Clarity Share', 'OK', 'Error')
        exit 1
    }
}
