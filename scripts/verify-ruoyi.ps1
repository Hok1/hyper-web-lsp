#Requires -Version 7.3
param(
    [Parameter(Mandatory)][string]$Root,
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][string]$CacheParent,
    [Parameter(Mandatory)][ValidateSet('sample','full')][string]$Group,
    [ValidateRange(1,100)][int]$Rounds = 1
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$rootDir = Get-Item -LiteralPath $Root
$parent = Get-Item -LiteralPath $CacheParent
if (!$rootDir.PSIsContainer -or !$parent.PSIsContainer -or
    ($rootDir.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
    ($parent.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
    $parent.FullName.Equals($rootDir.FullName,[StringComparison]::OrdinalIgnoreCase) -or
    $parent.FullName.StartsWith($rootDir.FullName.TrimEnd('\')+'\',[StringComparison]::OrdinalIgnoreCase)) {
    throw 'Use separate real directories for the authorized snapshot and private cache.'
}
$expectedFiles, $expectedRoutes = if ($Group -eq 'full') { 166,121 } else { 4,27 }
$previous = $env:WEB_PROBE_CACHE
$baseline = $null
try {
    for ($round=1; $round -le $Rounds; $round++) {
        $directory = Join-Path $parent.FullName ('web-g2-' + [guid]::NewGuid().ToString('N'))
        $env:WEB_PROBE_CACHE = [IO.Directory]::CreateDirectory($directory).FullName
        foreach ($mode in 'legacy','shared','manifest','cached','manifest-cached','cached-edit') {
            $json = & "$PSScriptRoot/routes-probe.ps1" -Root $rootDir.FullName -Executable $Executable -Groups $Group -Modes $mode -Rounds 1 -IncludeFacts
            $row = ConvertFrom-Json -InputObject $json -AsHashtable
            if ($row.group -ne $Group -or $row.mode -ne $mode -or $row.peak_working_set -le 0) {
                throw "Missing process evidence for $mode round $round"
            }
            if ($row.files -ne $expectedFiles -or $row.routes -ne $expectedRoutes -or
                $row.facts.Count -ne $expectedRoutes -or [string]::IsNullOrWhiteSpace($row.reason)) {
                throw "Coverage or Partial reason mismatch in $mode round $round"
            }
            # Each request revision was validated in Rust. Suppress private URI and path data.
            $facts = foreach ($fact in $row.facts) {
                $fact.Remove('revision')
                ConvertTo-Json -InputObject $fact -Depth 8 -Compress
            }
            if ($null -eq $baseline) { $baseline = $facts }
            for ($i=0; $i -lt $facts.Count; $i++) {
                if ($baseline[$i] -cne $facts[$i]) { throw "Route $i differs in $mode round $round" }
            }
            $row['exact'] = @($row.facts | Where-Object confidence -eq 'exact').Count
            $row['inferred'] = @($row.facts | Where-Object confidence -eq 'inferred').Count
            $row.Remove('facts')
            if ($mode -in 'shared','cached','manifest-cached','cached-edit') {
                if ($row.parses[0] -ne $row.parses[1]) { throw "Hot parse in $mode" }
                if ($mode -in 'shared','cached-edit' -and ($row.parses[2] - $row.parses[1]) -ne 1) {
                    throw "Edit reparse mismatch in $mode"
                }
                if ($mode -eq 'cached' -and ($row.disk.writes -lt 1 -or $row.disk.hits -ne 0 -or $row.parses[0] -lt 1)) {
                    throw 'Empty cache was not cold'
                }
                if ($mode -in 'manifest-cached','cached-edit' -and ($row.disk.hits -lt 1 -or $row.parses[0] -ne 0)) {
                    throw "No verified warm restart in $mode"
                }
            }
            $row.round = $round
            ConvertTo-Json -InputObject $row -Depth 5 -Compress
        }
    }
} finally {
    $env:WEB_PROBE_CACHE = $previous
}
