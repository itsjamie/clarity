[CmdletBinding(DefaultParameterSetName='Signed')]
param(
    [Parameter(Mandatory, ParameterSetName='Signed')]
    [ValidatePattern('^[0-9a-fA-F]{40}$')][string]$SigningThumbprint,
    [Parameter(Mandatory, ParameterSetName='Unsigned')][switch]$Unsigned,
    [Parameter(Mandatory, ParameterSetName='Development')][switch]$SelfSign,
    [uint16]$Revision = 0,
    [string]$TimestampUrl = 'http://timestamp.digicert.com'
)
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path "$PSScriptRoot\..\..").Path
$gst = $env:GSTREAMER_1_0_ROOT_MSVC_X86_64
if (!(Test-Path "$gst\bin\gst-launch-1.0.exe")) { throw 'Set GSTREAMER_1_0_ROOT_MSVC_X86_64 to the MSVC x64 development installation.' }
$env:PATH = "$gst\bin;$env:PATH"
$env:PKG_CONFIG_PATH = "$gst\lib\pkgconfig"
$sdk = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\makeappx.exe" |
    Sort-Object { [version]$_.Directory.Parent.Name } -Descending | Select-Object -First 1
if (!$sdk) { throw 'Install the Windows 10 or 11 SDK packaging tools.' }
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$vs = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
$crt = Get-ChildItem "$vs\VC\Redist\MSVC\*\x64\Microsoft.VC*.CRT" -Directory |
    Sort-Object { [version]$_.Parent.Parent.Name } -Descending | Select-Object -First 1
if (!$crt) { throw 'Install the x64 Visual C++ redistributable files in Visual Studio Build Tools.' }
if ($SelfSign) {
    $subject = 'CN=Clarity Share Local Development'
    $cert = Get-ChildItem Cert:\CurrentUser\My -CodeSigningCert |
        Where-Object { $_.Subject -eq $subject -and $_.HasPrivateKey -and $_.NotAfter -gt (Get-Date).AddDays(1) } |
        Sort-Object NotAfter -Descending | Select-Object -First 1
    if (!$cert) {
        $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject $subject -CertStoreLocation Cert:\CurrentUser\My -KeyExportPolicy NonExportable -HashAlgorithm SHA256
    }
    $SigningThumbprint = $cert.Thumbprint
} elseif (!$Unsigned) {
    $cert = Get-Item "Cert:\CurrentUser\My\$SigningThumbprint"
    if (!$cert.HasPrivateKey) { throw 'The selected signing certificate needs a private key.' }
}
$work = $null
Push-Location $repo
try {
    cargo build --release --locked -p clarity-desktop -p clarity-client -p clarity-launcher
    if ($LASTEXITCODE) { throw 'Release build failed.' }
    $metadata = cargo metadata --format-version 1 --no-deps | ConvertFrom-Json
    $version = ($metadata.packages | Where-Object name -eq clarity-desktop).version
    $target = $metadata.target_directory
    $out = (New-Item -Force -ItemType Directory "$target\windows-package").FullName
    $work = (New-Item -ItemType Directory "$out\stage-$([guid]::NewGuid())").FullName
    $stage = (New-Item -ItemType Directory "$work\payload").FullName
    foreach ($dir in 'bin','share\licenses','Assets') {
        New-Item -ItemType Directory "$stage\$dir" | Out-Null
    }
    Copy-Item "$target\release\clarity.exe","$target\release\clarity-gui.exe","$target\release\clarity-launcher.exe","$($crt.FullName)\*.dll" "$stage\bin"
    # Windows looks for a packaged program's libraries only here and in System32, never on
    # PATH. Anything else would keep the installed app from starting at all.
    $dumpbin = Get-ChildItem "$vs\VC\Tools\MSVC\*\bin\Hostx64\x64\dumpbin.exe" | Select-Object -Last 1
    foreach ($program in Get-ChildItem "$stage\bin\*.exe") {
        $imports = (& $dumpbin.FullName /nologo /dependents $program.FullName) -join "`n"
        if ($LASTEXITCODE) { throw "Could not read the imports of $($program.Name)." }
        foreach ($library in [regex]::Matches(($imports -split 'delay load dependencies')[0], '(?im)^\s+(\S+\.dll)$')) {
            $file = $library.Groups[1].Value
            if ($file -like 'api-ms-win-*') { continue }
            if (!(Test-Path "$stage\bin\$file") -and !(Test-Path "$env:SystemRoot\System32\$file")) {
                throw "$($program.Name) needs $file before it starts. Load it on first use: see crates\clarity-media\windows-delay-load.rs."
            }
        }
    }
    Copy-Item "$repo\LICENSE" $stage
    Copy-Item "$gst\share\licenses\dump-versions\LGPL-2.1-or-later.txt","$repo\deploy\windows\GStreamer.txt" "$stage\share\licenses"
    Copy-Item "$repo\crates\clarity-desktop\assets\fonts\NotoEmoji-OFL.txt","$repo\crates\clarity-protocol\data\gemoji-LICENSE.txt" "$stage\share\licenses"
    Copy-Item "$repo\crates\clarity-desktop\assets\clarity-logo.svg" "$stage\Assets\source.svg"
    Push-Location "$stage\Assets"
    try {
        foreach ($asset in (@{Store=50; Tile=150; Icon=44}).GetEnumerator()) {
            $size = $asset.Value
            & gst-launch-1.0.exe -q filesrc location=source.svg '!' rsvgdec '!' videoscale '!' "video/x-raw,width=$size,height=$size" '!' videoconvert '!' pngenc '!' filesink "location=$($asset.Key).png"
            if ($LASTEXITCODE) { throw 'Could not render installer artwork.' }
        }
    } finally { Pop-Location }
    Remove-Item -LiteralPath "$stage\Assets\source.svg"
    [xml]$manifest = Get-Content "$PSScriptRoot\AppxManifest.xml" -Raw
    $manifest.Package.Identity.Version = "$version.$Revision"
    if ($Revision) { $version = "$version.$Revision" }
    $suffix = '-unsigned'
    if (!$Unsigned) { $manifest.Package.Identity.Publisher = $cert.Subject; $suffix = '' }
    if ($SelfSign) { $suffix = '-development'; $manifest.Package.Identity.Name = 'ClarityShare.Desktop.Development' }
    $manifest.Save("$stage\AppxManifest.xml")
    $asset = "ClarityShare-$version-x64$suffix.msix"
    $package = Join-Path $work $asset
    & $sdk.FullName pack /d $stage /p $package
    if ($LASTEXITCODE) { throw 'MSIX packing failed.' }
    if (!$Unsigned) {
        $sign = Join-Path $sdk.DirectoryName signtool.exe
        $timestamp = @()
        if (!$SelfSign) { $timestamp = @('/tr', $TimestampUrl, '/td', 'SHA256') }
        & $sign sign /sha1 $SigningThumbprint /fd SHA256 @timestamp $package
        if ($LASTEXITCODE) { throw 'MSIX signing failed.' }
        if ($SelfSign) {
            if ((Get-AuthenticodeSignature $package).SignerCertificate.Thumbprint -ne $cert.Thumbprint) {
                throw 'The package signer does not match the development certificate.'
            }
            Export-Certificate -Cert $cert -FilePath ([IO.Path]::ChangeExtension($package,'cer')) | Out-Null
        } else {
            & $sign verify /pa $package
            if ($LASTEXITCODE) { throw 'MSIX signature verification failed.' }
            . "$PSScriptRoot\feed.ps1"
            New-ClarityFeed -Manifest $manifest -PackagePath $package -OutputDirectory $work
        }
    }
    # Hash the final bytes, including any signature. Keep a failed pack or
    # signing attempt out of the directory used for artifact collection.
    $digest = (Get-FileHash -LiteralPath $package -Algorithm SHA256).Hash.ToLowerInvariant()
    "$digest  $asset" | Set-Content -LiteralPath "$package.sha256" -Encoding ASCII
    Move-Item -LiteralPath $package -Destination $out -Force
    Move-Item -LiteralPath "$package.sha256" -Destination $out -Force
    if ($SelfSign) {
        Move-Item -LiteralPath ([IO.Path]::ChangeExtension($package,'cer')) -Destination $out -Force
    } elseif (!$Unsigned) {
        Move-Item -LiteralPath "$work\ClarityShare.appinstaller" -Destination $out -Force
        Write-Output "Release tag v$($manifest.Package.Identity.Version) needs this MSIX and ClarityShare.appinstaller"
    }
    Write-Output (Join-Path $out $asset)
} finally {
    Pop-Location
    if ($work -and (Split-Path (Resolve-Path $work).Path -Parent) -eq $out) {
        Remove-Item -LiteralPath $work -Recurse -Force
    }
}
