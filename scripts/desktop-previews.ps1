# Run from PowerShell on Windows with the MSVC GStreamer SDK installed.
$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '..')
try {
    $sdk = $env:GSTREAMER_1_0_ROOT_MSVC_X86_64
    $oldPath = $env:PATH
    $oldPkg = $env:PKG_CONFIG_PATH
    if ($sdk) {
        $env:PATH = "$sdk\bin;$oldPath"
        $env:PKG_CONFIG_PATH = "$sdk\lib\pkgconfig"
    }
    cargo build --locked -p clarity-desktop
    if ($LASTEXITCODE) { throw 'Desktop build failed' }
    $out = New-Item -ItemType Directory -Path "target\previews-$([guid]::NewGuid())"
    $sections = @{'settings.sharing'='Screen sharing'; 'settings.quick'='Quick Share'; 'settings.network'='Network'}
    foreach ($scene in 'onboarding','home','friends','groups.empty','groups','settings','settings.sharing','settings.quick','settings.network','home.create','home.join','room') {
        $info = New-Object System.Diagnostics.ProcessStartInfo
        $info.FileName = (Resolve-Path 'target\debug\clarity-gui.exe').Path
        $info.UseShellExecute = $false
        $info.WindowStyle = 'Hidden'
        $vars = $info.EnvironmentVariables
        foreach ($key in @($vars.Keys)) {
            if ($key -like 'CLARITY_*') { $vars.Remove($key) }
        }
        $vars['CLARITY_CONFIG_DIR'] = Join-Path $out.FullName "$scene-profile"
        $vars['CLARITY_SCENE'] = $scene
        if ($sections.ContainsKey($scene)) {
            $vars['CLARITY_SCENE'] = 'settings'
            $vars['CLARITY_SETTINGS_SECTION'] = $sections[$scene]
        }
        $vars['CLARITY_SHOT'] = Join-Path $out.FullName "$scene.png"
        if ($scene -ne 'onboarding') { $vars['CLARITY_SEED_DEMO'] = '1' }
        $process = [Diagnostics.Process]::Start($info)
        try {
            if (!$process.WaitForExit(30000)) {
                $process.Kill()
                throw "Timed out rendering $scene"
            }
            if ($process.ExitCode -ne 0) { throw "Failed to render $scene" }
            (Get-Item -LiteralPath $vars['CLARITY_SHOT']).FullName
        } finally { $process.Dispose() }
    }
} finally {
    $env:PATH = $oldPath
    $env:PKG_CONFIG_PATH = $oldPkg
    Pop-Location
}
