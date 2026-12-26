# Exercise the offline gate against two actual installers, without executing them.
param(
    [Parameter(Mandatory)][string]$BasePackage,
    [Parameter(Mandatory)][string]$UpdatePackage
)
$ErrorActionPreference = 'Stop'
$check = Join-Path $PSScriptRoot 'check-upgrade.ps1'
$pair = & $check $BasePackage $UpdatePackage
if ($pair.Count -ne 2) { throw 'Expected two installers' }

function Assert-Rejected([string]$First, [string]$Second, [string]$Reason) {
    try { & $check $First $Second | Out-Null }
    catch {
        if ($_.Exception.Message -notlike "*$Reason*") { throw }
        return
    }
    throw "Expected rejection for $Reason"
}

Assert-Rejected $UpdatePackage $BasePackage 'higher version'
Assert-Rejected $BasePackage $BasePackage 'higher version'
$root = (New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString()))).FullName
try {
    $fake = Join-Path $root 'ClarityShare-99.0.0-x64-Setup.exe'
    Copy-Item -LiteralPath $UpdatePackage -Destination $fake
    Copy-Item -LiteralPath "$UpdatePackage.sha256" -Destination "$fake.sha256"
    Assert-Rejected $BasePackage $fake 'Checksum mismatch'
    "$($pair[1].Hash)  $(Split-Path $fake -Leaf)" | Set-Content -LiteralPath "$fake.sha256" -Encoding ASCII
    Assert-Rejected $BasePackage $fake 'filename'
} finally {
    Remove-Item -LiteralPath $fake,"$fake.sha256" -Force -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $root
}
