[CmdletBinding(DefaultParameterSetName='Signed')]
param(
    [Parameter(Mandatory, ParameterSetName='Signed')]
    [ValidatePattern('^[0-9a-fA-F]{40}$')][string]$SigningThumbprint,
    [Parameter(Mandatory, ParameterSetName='Unsigned')][switch]$Unsigned,
    [Parameter(Mandatory, ParameterSetName='Development')][switch]$SelfSign,
    [Parameter(ParameterSetName='Signed')]
    [Parameter(ParameterSetName='Development')][switch]$VerifyUpdate,
    [uint16]$Revision = 0,
    [string]$Compiler = "$PSScriptRoot\..\..\target\installer-tools\inno-6.7.4\ISCC.exe",
    [ValidatePattern('^https?://[a-zA-Z0-9./:_-]+$')][string]$TimestampUrl = 'http://timestamp.digicert.com'
)
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path "$PSScriptRoot\..\..").Path
$gst = $env:GSTREAMER_1_0_ROOT_MSVC_X86_64
if (!(Test-Path "$gst\bin\gst-launch-1.0.exe")) { throw 'Set GSTREAMER_1_0_ROOT_MSVC_X86_64 to the MSVC x64 development installation.' }
$env:PATH = "$gst\bin;$env:PATH"
$env:PKG_CONFIG_PATH = "$gst\lib\pkgconfig"
if (!(Test-Path -LiteralPath $Compiler -PathType Leaf)) {
    if ($PSBoundParameters.ContainsKey('Compiler')) { throw "Compiler not found: $Compiler" }
    $Compiler = & "$PSScriptRoot\get-compiler.ps1"
}
$Compiler = (Resolve-Path -LiteralPath $Compiler).Path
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
if (!$Unsigned) {
    $sdk = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\signtool.exe" |
        Sort-Object { [version]$_.Directory.Parent.Name } -Descending | Select-Object -First 1
    if (!$sdk) { throw 'Install the Windows 10 or 11 SDK signing tools.' }
    $sign = $sdk.FullName
    $options = @('sign','/sha1',$SigningThumbprint,'/fd','SHA256')
    if (!$SelfSign) { $options += @('/tr',$TimestampUrl,'/td','SHA256') }
}

function Assert-ClaritySignature([string]$Path) {
    $signature = Get-AuthenticodeSignature -LiteralPath $Path
    if ($signature.SignerCertificate.Thumbprint -ne $SigningThumbprint -or
        $signature.Status -in @('HashMismatch','NotSigned')) {
        throw "Unexpected signature on $Path"
    }
    if (!$SelfSign) {
        & $sign verify /pa $Path
        if ($LASTEXITCODE) { throw "Authenticode verification failed for $Path" }
    }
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
    foreach ($dir in 'bin','share\licenses') {
        New-Item -ItemType Directory "$stage\$dir" | Out-Null
    }
    Copy-Item "$target\release\clarity.exe","$target\release\clarity-gui.exe","$target\release\clarity-launcher.exe","$($crt.FullName)\*.dll" "$stage\bin"
    # Nothing on the build machine's PATH may be needed to start a fresh installation.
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
    # Use the same multi-resolution icon as the desktop executable.
    $icon = Get-ChildItem "$target\release\build\clarity-desktop-*\out\clarity.ico" |
        Sort-Object LastWriteTime -Descending | Select-Object -First 1
    if (!$icon) { throw 'Missing desktop icon from the release build.' }
    $full = "$version.$Revision"
    $label = if ($Revision) { $full } else { $version }
    $suffix = if ($SelfSign) { '-development' } elseif ($Unsigned) { '-unsigned' } else { '' }
    $name = "ClarityShare-$label-x64$suffix-Setup"
    $asset = "$name.exe"
    $package = Join-Path $work $asset
    $arguments = @('/Q',"/O$work","/F$name","/DVersion=$full","/DPayload=$stage","/DIcon=$($icon.FullName)")
    if ($Unsigned) {
        $arguments += '/DUnsigned'
    } else {
        if ($SelfSign) { $arguments += '/DDevelopment' }
        # Sign only the staged copies. The compiler also signs its own
        # temporary setup programs and the installed uninstaller.
        foreach ($program in Get-ChildItem "$stage\bin\*.exe") {
            & $sign @options $program.FullName
            if ($LASTEXITCODE) { throw "Could not sign $($program.Name)." }
            Assert-ClaritySignature $program.FullName
        }
        $arguments += '/Sclarity=$q' + $sign + '$q ' + ($options -join ' ') + ' $f'
    }
    & $Compiler @arguments "$PSScriptRoot\Clarity.iss"
    if ($LASTEXITCODE -or !(Test-Path -LiteralPath $package)) { throw 'EXE packaging failed.' }
    if (!$Unsigned) { Assert-ClaritySignature $package }
    if ([version](Get-Item -LiteralPath $package).VersionInfo.FileVersion.Trim() -ne [version]$full) {
        throw 'The installer version does not match the build.'
    }
    # Hash the final bytes, including any signature. Keep a failed pack or
    # signing attempt out of the directory used for artifact collection.
    $digest = (Get-FileHash -LiteralPath $package -Algorithm SHA256).Hash.ToLowerInvariant()
    "$digest  $asset" | Set-Content -LiteralPath "$package.sha256" -Encoding ASCII
    if ($VerifyUpdate) {
        # Exercise the actual updater against the exact bytes about to ship,
        # before the signed executables disappear with the staging directory.
        $previousSetup = $env:CLARITY_TEST_SETUP
        $previousBin = $env:CLARITY_TEST_BIN
        try {
            $env:CLARITY_TEST_SETUP = $package
            $env:CLARITY_TEST_BIN = Join-Path $stage 'bin'
            cargo test --locked -p clarity-desktop --bin clarity-gui updates::windows::tests::signed_setup_matches_the_packaged_binaries -- --ignored --exact --nocapture |
                Tee-Object -Variable verification
            if ($LASTEXITCODE -or !($verification -match 'test result: ok\. 1 passed;')) {
                throw 'The desktop updater did not accept the signed package and pass its rejection checks.'
            }
        } finally {
            $env:CLARITY_TEST_SETUP = $previousSetup
            $env:CLARITY_TEST_BIN = $previousBin
        }
    }
    Move-Item -LiteralPath $package -Destination $out -Force
    Move-Item -LiteralPath "$package.sha256" -Destination $out -Force
    Write-Output (Join-Path $out $asset)
} finally {
    Pop-Location
    if ($work -and (Split-Path (Resolve-Path $work).Path -Parent) -eq $out) {
        Remove-Item -LiteralPath $work -Recurse -Force
    }
}
