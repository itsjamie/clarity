# Install the pinned Inno Setup compiler under target without registering it on
# the build machine. Only the build needs this tool.
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
$tools = (New-Item -ItemType Directory -Force "$PSScriptRoot\..\..\target\installer-tools").FullName
$version = '6.7.4'
$setup = "$tools\innosetup-$version.exe"
$uri = "https://github.com/jrsoftware/issrc/releases/download/is-6_7_4/innosetup-$version.exe"
$expected = 'a549929319f9120716677c685535ca4671e4b937b5fdc87e2585f32d8eb30e8c'
if (!(Test-Path -LiteralPath $setup) -or (Get-FileHash -LiteralPath $setup).Hash -ne $expected) {
    Invoke-WebRequest -UseBasicParsing -Uri $uri -OutFile $setup
}
if ((Get-FileHash -LiteralPath $setup).Hash -ne $expected) { throw 'Inno Setup checksum mismatch.' }
$dest = "$tools\inno-$version"
$argsList = "/CURRENTUSER /PORTABLE=1 /VERYSILENT /NORESTART /SUPPRESSMSGBOXES /DIR=`"$dest`""
$process = Start-Process -FilePath $setup -ArgumentList $argsList -PassThru -Wait -WindowStyle Hidden
if ($process.ExitCode -or !(Test-Path -LiteralPath "$dest\ISCC.exe")) {
    throw "Could not extract the Inno Setup compiler ($($process.ExitCode))."
}
Write-Output "$dest\ISCC.exe"
