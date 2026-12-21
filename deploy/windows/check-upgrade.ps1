# Offline metadata and integrity checks. This never trusts a certificate or
# installs a package. Verify signatures separately before installation.
param(
    [Parameter(Mandatory)][string]$BasePackage,
    [Parameter(Mandatory)][string]$UpdatePackage
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression.FileSystem

function Read-ClarityPackage {
    param([string]$Path)
    $file = Get-Item -LiteralPath $Path
    $hash = (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    $checksum = Get-Content -LiteralPath ($file.FullName + '.sha256') -Raw
    if (!$checksum -or $checksum.TrimEnd("`r","`n") -cne "$hash  $($file.Name)") {
        throw "Checksum mismatch for $($file.Name)"
    }
    $archive = [IO.Compression.ZipFile]::OpenRead($file.FullName)
    try {
        $manifest = [xml]::new()
        $manifest.XmlResolver = $null
        $stream = $archive.GetEntry('AppxManifest.xml').Open()
        try { $manifest.Load($stream) } finally { $stream.Dispose() }
    } finally { $archive.Dispose() }
    $id = $manifest.Package.Identity
    $version = [version]$id.Version
    if ($version.Revision -lt 0 -or $id.ProcessorArchitecture -cne 'x64' -or !$id.Publisher) {
        throw 'Invalid x64 MSIX identity'
    }
    $label = if ($version.Revision) { $version.ToString() } else { $version.ToString(3) }
    $suffix = switch -CaseSensitive ($id.Name) {
        'ClarityShare.Desktop.Development' { '-development' }
        'ClarityShare.Desktop' { if ($file.Name.EndsWith('-unsigned.msix')) { '-unsigned' } else { '' } }
        default { throw 'Unexpected Clarity package identity' }
    }
    if ($file.Name -cne "ClarityShare-$label-x64$suffix.msix") {
        throw 'MSIX filename does not match the manifest'
    }
    [pscustomobject]@{
        Path = $file.FullName
        Version = $version
        Name = $id.Name
        Publisher = $id.Publisher
        Suffix = $suffix
    }
}

$base = Read-ClarityPackage $BasePackage
$update = Read-ClarityPackage $UpdatePackage
if ($base.Name -cne $update.Name -or $base.Publisher -cne $update.Publisher -or $base.Suffix -cne $update.Suffix) {
    throw 'MSIX identity or package type changed'
}
if ($update.Version -le $base.Version) { throw 'MSIX upgrade requires a higher version' }
$base
$update
