param(
    [Parameter(Mandatory = $true)][int]$RootProcessId,
    [Parameter(Mandatory = $true)][string]$Scenario,
    [Parameter(Mandatory = $true)][string]$OutputPath,
    [ValidateRange(1, 300)][int]$Samples = 10,
    [ValidateRange(100, 10000)][int]$IntervalMs = 1000
)
$ErrorActionPreference = "Stop"
$root = Get-Process -Id $RootProcessId
$started = $root.StartTime
$rows = for ($sample = 0; $sample -lt $Samples; $sample++) {
    $root = Get-Process -Id $RootProcessId
    if ($root.StartTime -ne $started) { throw "Root PID was reused; discard this measurement." }
    $inventory = @(Get-CimInstance Win32_Process)
    $ids = [System.Collections.Generic.HashSet[int]]::new()
    [void]$ids.Add($RootProcessId)
    do {
        $added = $false
        foreach ($entry in $inventory) {
            if ($ids.Contains([int]$entry.ParentProcessId) -and $ids.Add([int]$entry.ProcessId)) {
                $added = $true
            }
        }
    } while ($added)
    $processes = @(
        foreach ($processId in $ids) {
            $process = Get-Process -Id $processId -ErrorAction SilentlyContinue
            if ($null -ne $process) {
                [pscustomobject]@{
                    id = $processId
                    name = $process.ProcessName
                    kind = if (($inventory | Where-Object ProcessId -EQ $processId).CommandLine -match '--type=([^\s]+)') {
                        $Matches[1]
                    } else { "host" }
                    workingSetBytes = $process.WorkingSet64
                    privateBytes = $process.PrivateMemorySize64
                }
            }
        }
    )
    [pscustomobject]@{
        timestamp = [DateTimeOffset]::Now.ToString("o")
        scenario = $Scenario
        processes = $processes
        workingSetBytes = ($processes | Measure-Object workingSetBytes -Sum).Sum
        privateBytes = ($processes | Measure-Object privateBytes -Sum).Sum
    }
    Start-Sleep -Milliseconds $IntervalMs
}
$rows | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $OutputPath -Encoding utf8
$rows | Measure-Object workingSetBytes, privateBytes -Minimum -Maximum -Average
