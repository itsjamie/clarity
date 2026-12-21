# Metadata fixtures only. Signing and registration run on the clean CI VM.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression.FileSystem
$root = (New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString()))).FullName
$check = Join-Path $PSScriptRoot 'check-upgrade.ps1'

function New-ClarityFixture {
    param([string]$Name, [string]$Version, [string]$Publisher = 'CN=Local Test')
    $path = Join-Path $root $Name
    [xml]$xml = Get-Content "$PSScriptRoot\AppxManifest.xml" -Raw
    $xml.Package.Identity.Name = 'ClarityShare.Desktop.Development'
    $xml.Package.Identity.Version = $Version
    $xml.Package.Identity.Publisher = $Publisher
    $zip = [IO.Compression.ZipFile]::Open($path, 'Create')
    try {
        $entry = $zip.CreateEntry('AppxManifest.xml').Open()
        try { $xml.Save($entry) } finally { $entry.Dispose() }
    } finally { $zip.Dispose() }
    $hash = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant()
    "$hash  $Name" | Set-Content -LiteralPath "$path.sha256" -Encoding ASCII
    return $path
}

function Assert-ClarityUpgradeRejected {
    param([string]$First, [string]$Second, [string]$Expected)
    try { & $check $First $Second | Out-Null } catch {
        if ($_.Exception.Message -like $Expected) { return }
        throw
    }
    throw "Invalid upgrade accepted. Expected $Expected"
}

try {
    $base = New-ClarityFixture 'ClarityShare-1.2.3-x64-development.msix' '1.2.3.0'
    $update = New-ClarityFixture 'ClarityShare-1.2.3.1-x64-development.msix' '1.2.3.1'
    $pair = & $check $base $update
    if ($pair.Count -ne 2 -or $pair[1].Version -ne [version]'1.2.3.1') { throw 'Incorrect upgrade pair' }
    Assert-ClarityUpgradeRejected $update $base 'MSIX upgrade requires*'
    Assert-ClarityUpgradeRejected $update $update 'MSIX upgrade requires*'
    $wrong = New-ClarityFixture 'ClarityShare-1.2.3.2-x64-development.msix' '1.2.3.2' 'CN=Other'
    Assert-ClarityUpgradeRejected $base $wrong 'MSIX identity*'
    $renamed = New-ClarityFixture 'ClarityShare-1.2.3.3-x64-development.msix' '1.2.3.1'
    Assert-ClarityUpgradeRejected $base $renamed 'MSIX filename*'
    Add-Content -LiteralPath $update -Value 'changed'
    Assert-ClarityUpgradeRejected $base $update 'Checksum mismatch*'
    'Windows package verification tests passed.'
} finally {
    Get-ChildItem -LiteralPath $root -File | Remove-Item
    Remove-Item -LiteralPath $root
}
