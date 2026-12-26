# One row per workload, using the median of each trial's nearest-rank percentile.
param([Parameter(Mandatory)] [string]$Csv)

$ErrorActionPreference = 'Stop'

function Get-TrialMedian([long[]]$Values) {
    [Array]::Sort($Values)
    $left = [Math]::Floor(($Values.Count - 1) / 2)
    $right = [Math]::Floor($Values.Count / 2)
    return ($Values[$left] + $Values[$right]) / 2
}

Import-Csv -LiteralPath $Csv | Group-Object -Property scene,workload,driver,phase | ForEach-Object {
    $trials = $_.Group
    $first = $trials[0]
    $medians = $trials.p50_ns | Measure-Object -Minimum -Maximum
    [pscustomobject]@{
        scene = $first.scene
        workload = $first.workload
        driver = $first.driver
        phase = $first.phase
        trials = $trials.Count
        p50_ns = Get-TrialMedian $trials.p50_ns
        p95_ns = Get-TrialMedian $trials.p95_ns
        p99_ns = Get-TrialMedian $trials.p99_ns
        min_p50_ns = $medians.Minimum
        max_p50_ns = $medians.Maximum
        samples = ($trials.n | Measure-Object -Sum).Sum
        over_120hz = ($trials.over_120hz | Measure-Object -Sum).Sum
    }
}
