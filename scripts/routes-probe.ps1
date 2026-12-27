param(
    [Parameter(Mandatory)][string]$Root,
    [Parameter(Mandatory)][string]$Executable,
    [string[]]$Groups = @("file", "full", "js", "ts", "vue"),
    [ValidateSet("legacy","shared","cached","cached-edit","manifest","manifest-cached")]
    [string[]]$Modes = @("legacy","shared"),
    [int]$Rounds = 3,
    [switch]$IncludeFacts
)
$ErrorActionPreference = "Stop"
foreach ($group in $Groups) {
    foreach ($mode in $Modes) {
        for ($round = 1; $round -le $Rounds; $round++) {
            $info = [Diagnostics.ProcessStartInfo]::new((Resolve-Path -LiteralPath $Executable).Path)
            $info.UseShellExecute = $false
            $info.CreateNoWindow = $true
            $info.RedirectStandardOutput = $true
            $info.RedirectStandardInput = $true
            foreach ($part in @((Resolve-Path -LiteralPath $Root).Path, $mode, $group, "--hold")) {
                $info.ArgumentList.Add($part)
            }
            if ($IncludeFacts) {
                $info.ArgumentList.Add("--facts")
                $info.StandardOutputEncoding = [Text.Encoding]::UTF8
            }
            $proc = [Diagnostics.Process]::Start($info)
            try {
                $line = $proc.StandardOutput.ReadLine()
                if (!$line) { throw "No result for $mode $group" }
                $proc.Refresh()
                $peak = $proc.PeakWorkingSet64
                $proc.StandardInput.Close()
                $proc.WaitForExit()
                if ($proc.ExitCode) { throw "Probe failed for $mode $group" }
                $row = ConvertFrom-Json -InputObject $line -AsHashtable
                $row["peak_working_set"] = $peak
                $row["round"] = $round
                ConvertTo-Json -InputObject $row -Depth 10 -Compress
            } finally {
                $proc.StandardInput.Close()
                $proc.Dispose()
            }
        }
    }
}
