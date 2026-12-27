# From the repository root on Windows. See docs/UI-BENCHMARK.md.
[CmdletBinding()]
param(
    [ValidateRange(1, 100)] [int]$Trials = 6,
    [ValidateSet('vulkan', 'dx12')] [string]$Backend = 'vulkan',
    [string]$Output = "target\ui-bench-$(Get-Date -Format yyyyMMdd-HHmmss)",
    [string]$DesktopManifest = 'Cargo.toml',
    [switch]$SkipDesktop,
    [switch]$RecordCpuLoad,
    [switch]$Quick
)

$ErrorActionPreference = 'Stop'

function Get-BenchmarkBinary([string]$Name, [string[]]$CargoArgs) {
    $events = & cargo +1.101.0 @CargoArgs --release --locked --message-format=json-render-diagnostics
    if ($LASTEXITCODE) { throw "Could not build $Name" }
    $paths = @($events | ConvertFrom-Json | Where-Object {
        $_.reason -eq 'compiler-artifact' -and $_.target.name -eq $Name -and $_.executable
    } | ForEach-Object { $_.executable })
    if ($paths.Count -ne 1) { throw "Expected one executable for $Name" }
    return $paths[0]
}

function Add-Trial([string]$Path, [int]$Trial, [string[]]$Rows) {
    if ($Rows.Count -lt 2) { throw "No results in trial $Trial" }
    if ($Trial -eq 1) { Set-Content -LiteralPath $Path -Encoding ascii -Value "trial,$($Rows[0])" }
    $Rows | Select-Object -Skip 1 | ForEach-Object { "$Trial,$_" } |
        Add-Content -LiteralPath $Path -Encoding ascii
}

$oldPath = $env:PATH
$oldPkg = $env:PKG_CONFIG_PATH
$oldBackend = $env:WGPU_BACKEND
$oldScale = $env:CLARITY_BENCH_SCALE
$counter = $null
try {
    $sdk = $env:GSTREAMER_1_0_ROOT_MSVC_X86_64
    if ($sdk -and !$SkipDesktop) {
        $env:PATH = "$sdk\bin;$oldPath"
        $env:PKG_CONFIG_PATH = "$sdk\lib\pkgconfig"
    }
    $out = (New-Item -ItemType Directory -Path $Output).FullName
    Write-Host "Saving results in $out"
    $pair = Get-BenchmarkBinary 'clarity-ui-bench' @('build', '--manifest-path', "$PSScriptRoot\Cargo.toml")
    if (!$SkipDesktop) {
        $desktop = Get-BenchmarkBinary 'clarity-gui' @(
            'test', '--manifest-path', $DesktopManifest, '--no-run', '-p', 'clarity-desktop', '--bin', 'clarity-gui'
        )
    }
    $env:WGPU_BACKEND = $Backend
    if ($RecordCpuLoad) {
        $counter = [Diagnostics.PerformanceCounter]::new('Processor', '% Processor Time', '_Total')
    }
    for ($i = 1; $i -le $Trials; $i++) {
        $folder = Join-Path $out "trial-$i"
        $flags = @()
        if ($i % 2 -eq 0) { $flags += '--reverse' }
        if ($Quick) { $flags += '--quick' }
        Write-Host "Running trial $i of $Trials $flags"
        if ($counter) { [void]$counter.NextValue() }
        & $pair $folder @flags | Out-File -Encoding utf8 -LiteralPath "$folder.log"
        if ($LASTEXITCODE) { throw "GPU benchmark failed in trial $i" }
        if ($counter) {
            $mean = $counter.NextValue().ToString('F1', [Globalization.CultureInfo]::InvariantCulture)
            Add-Content -LiteralPath "$folder\run.txt" -Encoding ascii -Value "system_cpu_pct=$mean"
            Write-Host "Mean system CPU during paired workloads was $mean%"
        }
        $info = Get-Content -Raw -LiteralPath "$folder\run.txt" | ConvertFrom-StringData
        if ($info.wgpu -ne $Backend) { throw "Unexpected wgpu backend $($info.wgpu)" }
        if ($i -eq 1) { $initial = $info }
        if ($info.scale -ne $initial.scale -or $info.gpu -ne $initial.gpu) {
            throw 'Display scale or adapter changed between trials'
        }
        Add-Trial "$out\matched.csv" $i (Get-Content -LiteralPath "$folder\summary.csv")
        if (!$SkipDesktop) {
            $env:CLARITY_BENCH_SCALE = $info.scale
            # The release test binary uses the Windows GUI subsystem. Piping its
            # output keeps Windows PowerShell waiting for the process to exit.
            & $desktop tests::frame_benchmark::desktop_frame_costs --exact --ignored --nocapture --test-threads=1 |
                Out-File -Encoding utf8 -LiteralPath "$folder\desktop.log"
            if ($LASTEXITCODE) { throw "Desktop benchmark failed in trial $i" }
            $lines = Get-Content -LiteralPath "$folder\desktop.log"
            Add-Trial "$out\desktop.csv" $i ($lines -match '^(fixture|desktop),')
        }
    }
    $tables = @('matched')
    if (!$SkipDesktop) { $tables += 'desktop' }
    foreach ($table in $tables) {
        & "$PSScriptRoot\summarize.ps1" -Csv "$out\$table.csv" |
            Export-Csv -LiteralPath "$out\$table-medians.csv" -Encoding ascii -NoTypeInformation
    }
    Write-Host "Finished $out"
} finally {
    if ($counter) { $counter.Dispose() }
    $env:PATH = $oldPath
    $env:PKG_CONFIG_PATH = $oldPkg
    $env:WGPU_BACKEND = $oldBackend
    $env:CLARITY_BENCH_SCALE = $oldScale
}
