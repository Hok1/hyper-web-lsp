# PowerShell 7, Windows x64. Run from the checkout root.
$ErrorActionPreference='Stop'
$exe=(Resolve-Path target/release/hyper-web-lsp.exe).Path
$root=Join-Path (Resolve-Path target).Path ("sample-"+[guid]::NewGuid())
New-Item -ItemType Directory $root | Out-Null
Add-Type -TypeDefinition @"
using System;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Threading;
using System.Collections.Generic;
public class WorkingSetSampler {
 [DllImport("psapi.dll")] static extern bool QueryWorkingSet(IntPtr process, [Out] ulong[] buffer, int bytes);
 public List<long[]> samples=new List<long[]>();
 Thread thread;
 public void Start(IntPtr handle) {
  thread=new Thread(()=> {
   ulong[] pages=new ulong[65536];
   var sw=Stopwatch.StartNew();
   while(QueryWorkingSet(handle,pages,pages.Length*8)) {
    long count=0;
    for(int i=1;i<=(int)pages[0];i++) if((pages[i]&256)==0) count++;
    samples.Add(new long[]{sw.ElapsedMilliseconds,count*Environment.SystemPageSize});
    Thread.Sleep(40);
   }
  });
  thread.IsBackground=true;
  thread.Start();
 }
 public void End(){thread.Join(1000);}
}
"@
function Invoke-Frame($method,$params,$id){
 $body=(@{jsonrpc='2.0';id=$id;method=$method;params=$params}|ConvertTo-Json -Depth 8 -Compress)
 $bytes=[Text.Encoding]::UTF8.GetBytes($body)
 $process.StandardInput.Write("Content-Length: $($bytes.Length)`r`n`r`n$body")
 $process.StandardInput.Flush()
 $length=[int]($process.StandardOutput.ReadLine().Split(':')[1])
 if($process.StandardOutput.ReadLine() -ne ''){throw 'frame'}
 $chars=[char[]]::new($length)
 if($process.StandardOutput.ReadBlock($chars,0,$length) -ne $length){throw 'truncated'}
 (-join $chars)|ConvertFrom-Json
}
$results=@()
$parent=$root
$env:HYPER_WEB_CACHE_DIR=Join-Path $parent 'cache'
foreach($n in 1000,10000){
 foreach($round in 1..3){
 $root=Join-Path $parent "$n-$round"
 New-Item -ItemType Directory $root | Out-Null
 $base=([uri]($root+'\')).AbsoluteUri
 for($i=0;$i -lt $n;$i++){
 [IO.File]::WriteAllText("$root\f$i.ts","export function user$i(){return fetch('/users/$i')} user$i()")
 }
 $si=[Diagnostics.ProcessStartInfo]::new($exe)
 foreach($arg in 'index','--json','--root',$root){$si.ArgumentList.Add($arg)}
 $si.UseShellExecute=$false
 $si.RedirectStandardOutput=$true
 $si.CreateNoWindow=$true
 $cold=[Diagnostics.Process]::Start($si)
 $monitor=[WorkingSetSampler]::new()
 $monitor.Start($cold.Handle)
 $index=$cold.StandardOutput.ReadToEnd()|ConvertFrom-Json
 $cold.WaitForExit()
 $monitor.End()
 $cold.Dispose()
 if($index.parsed -ne $n -or !$index.persistent){throw "cold index failed $index"}
 $hot=& $exe index --root $root --json | ConvertFrom-Json
 if($hot.reused -ne $n){throw "reuse failed $hot"}
 [IO.File]::WriteAllText("$root\f1.ts","export function changed(){}")
 $edit=& $exe index --root $root --json | ConvertFrom-Json
 if($edit.parsed -ne 1 -or $edit.reused -ne ($n-1)){throw 'edit count'}
 $start=[Diagnostics.ProcessStartInfo]::new($exe,'--stdio')
 $start.UseShellExecute=$false
 $start.RedirectStandardOutput=$true
 $start.RedirectStandardInput=$true
 $start.CreateNoWindow=$true
 $process=[Diagnostics.Process]::Start($start)
 $sampler=[WorkingSetSampler]::new()
 $sampler.Start($process.Handle)
 try{
 $timer=[Diagnostics.Stopwatch]::StartNew()
 $init=Invoke-Frame initialize @{rootUri=$base} 1
 $restart=$timer.Elapsed.TotalMilliseconds
 if(!$init.result.capabilities.definitionProvider){throw 'initialize'}
 $query=@{textDocument=@{uri=$base+'f0.ts'};position=@{line=0;character=52}}
 $times=foreach($i in 2..101){
 $timer.Restart()
 $answer=Invoke-Frame textDocument/definition $query $i
 $ms=$timer.Elapsed.TotalMilliseconds
 if($answer.result.Count -ne 1 -or $answer.result[0].range.start.character -ne 16){throw 'definition'}
 $ms
 }
 Start-Sleep -Milliseconds 160
 $null=Invoke-Frame shutdown @{} 102
 $exit='{"jsonrpc":"2.0","method":"exit"}'
 $process.StandardInput.Write("Content-Length: $($exit.Length)`r`n`r`n$exit")
 $process.StandardInput.Close()
 if(!$process.WaitForExit(5000) -or $process.ExitCode -ne 0){throw 'exit'}
 $sampler.End()
 $sizes=@($sampler.samples | ForEach-Object {$_[1]} | Sort-Object)
 if(!$sizes.Count){throw 'no samples'}
 $results+=@{files=$n;round=$round;cold=$index;hot=$hot;edit=$edit;coldSamples=$monitor.samples;coldPeak=($monitor.samples|ForEach-Object {$_[1]}|Measure-Object -Maximum).Maximum;indexUs=$index.elapsedMicros;restartMs=$restart;definitionMs=$times;p95Ms=($times|Sort-Object)[94];peakBytes=$sizes[-1];medianBytes=$sizes[[math]::Floor($sizes.Count/2)];samples=$sampler.samples}
 $results|ConvertTo-Json -Depth 8 -Compress|Set-Content target/measurements.json
 }finally{if(!$process.HasExited){$process.Kill()};$process.Dispose()}
 }
}
$results|ConvertTo-Json -Depth 8 -Compress|Set-Content target/measurements.json
$results|ForEach-Object {[pscustomobject]$_}|Format-Table files,round,indexUs,restartMs,p95Ms,peakBytes,medianBytes

