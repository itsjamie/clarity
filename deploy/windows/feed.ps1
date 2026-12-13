function New-ClarityFeed {
    param([xml]$Manifest, [string]$PackagePath, [string]$OutputDirectory)
    $identity = $Manifest.Package.Identity
    if ($identity.Name -ne 'ClarityShare.Desktop' -or $identity.ProcessorArchitecture -ne 'x64') {
        throw 'Only production x64 packages can use the stable feed.'
    }
    $version = [version]$identity.Version
    $asset = [IO.Path]::GetFileName($PackagePath)
    $filenameVersion = if ($version.Revision -eq 0) { $version.ToString(3) } else { $version.ToString() }
    if ($version.Revision -lt 0 -or $asset -cne "ClarityShare-$filenameVersion-x64.msix") {
        throw 'Invalid release version or asset name.'
    }
    $base = 'https://github.com/itsjamie/clarity/releases'
    [xml]$feed = @'
<AppInstaller xmlns="http://schemas.microsoft.com/appx/appinstaller/2018">
  <MainPackage/>
  <UpdateSettings>
    <OnLaunch HoursBetweenUpdateChecks="12" ShowPrompt="false" UpdateBlocksActivation="false"/>
    <AutomaticBackgroundTask/>
  </UpdateSettings>
</AppInstaller>
'@
    $feed.DocumentElement.SetAttribute('Uri', "$base/latest/download/ClarityShare.appinstaller")
    $feed.DocumentElement.SetAttribute('Version', "$version")
    $package = $feed.DocumentElement.FirstChild
    foreach ($name in 'Name','Publisher','Version','ProcessorArchitecture') {
        $package.SetAttribute($name, $identity.GetAttribute($name))
    }
    $package.SetAttribute('Uri', "$base/download/v$version/$asset")
    $feed.Save((Join-Path $OutputDirectory 'ClarityShare.appinstaller'))
}
