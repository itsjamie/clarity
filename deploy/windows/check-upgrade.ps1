# Offline metadata and integrity checks. This never trusts a certificate or
# installs a package. Verify signatures separately before installation.
param(
    [Parameter(Mandatory)][string]$BasePackage,
    [Parameter(Mandatory)][string]$UpdatePackage
)
$ErrorActionPreference = 'Stop'

function Read-ClarityPackage {
    param([string]$Path)
    $file = Get-Item -LiteralPath $Path
    $hash = (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    $checksum = Get-Content -LiteralPath ($file.FullName + '.sha256') -Raw
    if (!$checksum -or $checksum.TrimEnd("`r","`n") -cne "$hash  $($file.Name)") {
        throw "Checksum mismatch for $($file.Name)"
    }
    $info = $file.VersionInfo
    $version = [version]$info.FileVersion.Trim()
    $product = $info.ProductName.TrimEnd(' ')
    if ($version.Revision -lt 0 -or $info.CompanyName.TrimEnd(' ') -cne 'Clarity Share' -or
        $info.FileDescription.TrimEnd(' ') -cne "$product x64 Setup") {
        throw 'Unexpected x64 installer metadata'
    }
    $label = if ($version.Revision) { $version.ToString() } else { $version.ToString(3) }
    $suffix = switch -CaseSensitive ($product) {
        'Clarity Share (Development)' { '-development' }
        'Clarity Share (Unsigned)' { '-unsigned' }
        'Clarity Share' { '' }
        default { throw 'Unexpected Clarity installer' }
    }
    if ($file.Name -cne "ClarityShare-$label-x64$suffix-Setup.exe") {
        throw 'EXE filename does not match the installer version or channel'
    }
    $signature = Get-AuthenticodeSignature -LiteralPath $file.FullName
    $signer = $signature.SignerCertificate.Thumbprint
    if ($suffix -eq '-unsigned') {
        if ($signature.Status -ne 'NotSigned') { throw 'Unexpected signer on an unsigned build' }
    } elseif (!$signer -or $signature.Status -in @('HashMismatch','NotSigned')) {
        throw 'Missing or damaged installer signature'
    } elseif (!$suffix -and $signature.Status -ne 'Valid') {
        throw 'Publisher verification failed'
    }
    [pscustomobject]@{
        Path = $file.FullName
        Version = $version
        Name = $product
        Signer = $signer
        Hash = $hash
    }
}

$base = Read-ClarityPackage $BasePackage
$update = Read-ClarityPackage $UpdatePackage
if ($base.Name -cne $update.Name -or $base.Signer -cne $update.Signer) {
    throw 'Installer channel or signer changed'
}
if ($update.Version -le $base.Version) { throw 'An upgrade requires a higher version' }
$base
$update
