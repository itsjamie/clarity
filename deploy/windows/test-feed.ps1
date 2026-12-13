$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\feed.ps1"
[xml]$manifest = Get-Content "$PSScriptRoot\AppxManifest.xml" -Raw
$manifest.Package.Identity.Version = '1.2.3.4'
$manifest.Package.Identity.Publisher = 'CN=Example & Company'
$output = New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString()))
$path = Join-Path $output.FullName 'ClarityShare.appinstaller'
try {
    $params = @{ Manifest = $manifest; PackagePath = 'ClarityShare-1.2.3.4-x64.msix'; OutputDirectory = $output.FullName }
    New-ClarityFeed @params
    [xml]$xml = Get-Content $path -Raw
    $root = $xml.AppInstaller
    if ($root.Uri -ne 'https://github.com/itsjamie/clarity/releases/latest/download/ClarityShare.appinstaller' -or
        $root.MainPackage.Uri -ne 'https://github.com/itsjamie/clarity/releases/download/v1.2.3.4/ClarityShare-1.2.3.4-x64.msix' -or
        $root.MainPackage.Publisher -ne $manifest.Package.Identity.Publisher -or
        $root.Version -ne $root.MainPackage.Version -or $root.UpdateSettings.OnLaunch.UpdateBlocksActivation -ne 'false') {
        throw 'Invalid Windows update metadata'
    }
    $manifest.Package.Identity.Version = '1.2.3.0'
    try {
        New-ClarityFeed @params
        throw 'A stale MSIX entered the stable feed'
    } catch {
        if ($_.Exception.Message -notlike 'Invalid release version*') { throw }
    }
    $params.PackagePath = 'ClarityShare-1.2.3-x64.msix'
    New-ClarityFeed @params
    [xml]$xml = Get-Content $path -Raw
    if ($xml.AppInstaller.MainPackage.Uri -cne 'https://github.com/itsjamie/clarity/releases/download/v1.2.3.0/ClarityShare-1.2.3-x64.msix') {
        throw 'Incorrect zero-revision asset URL'
    }
    $manifest.Package.Identity.Name = 'ClarityShare.Desktop.Development'
    try { New-ClarityFeed @params } catch {
        if ($_.Exception.Message -like 'Only production*') { return }
        throw
    }
    throw 'A development package entered the stable feed'
} finally {
    Remove-Item -LiteralPath $path -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $output.FullName
}
