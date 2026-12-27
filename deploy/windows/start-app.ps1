# Exercise the installed launcher in the same folder as its Start shortcut.
param(
    [Parameter(Mandatory, Position = 0)]
    [ValidateSet('--check-runtime', '--install-runtime')][string]$Arguments,
    [ValidateSet('ClarityShare.Desktop.Development','ClarityShare.Desktop','ClarityShare.Desktop.Unsigned')]
    [string]$Name = 'ClarityShare.Desktop.Development',
    [int]$Seconds = 150
)
$ErrorActionPreference = 'Stop'
$key = "HKCU:\Software\ClarityShare\Installations\$Name"
$bin = Get-ItemPropertyValue -LiteralPath $key -Name Bin
$launcher = Join-Path $bin 'clarity-launcher.exe'
$process = Start-Process -FilePath $launcher -ArgumentList $Arguments -WorkingDirectory $bin -WindowStyle Hidden -PassThru
if (!$process.WaitForExit($Seconds * 1000)) {
    $process.Kill()
    throw "Clarity did not finish '$Arguments' in $Seconds seconds."
}
$process.ExitCode
