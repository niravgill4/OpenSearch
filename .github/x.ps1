param([string]$First)
$env:OPENSEARCH_LOOK_INSIDE = '1'
New-Item -ItemType Directory x -Force | Out-Null
$hung = @{}
$modes = @($First) + @('thread', 'nudge') * 25 + @('window') * 5
$n = 0
foreach ($m in $modes) {
  $n++
  $env:X_THREAD = if ($m -eq 'window') { $null } else { $m }
  $log = "x/$n.txt"
  $a = Start-Process target/debug/opensearch-browser.exe -PassThru -RedirectStandardError $log
  $w = [System.Diagnostics.Stopwatch]::StartNew()
  while ($w.Elapsed.TotalSeconds -lt 25 -and -not (Select-String -Quiet 'first page' $log)) { Start-Sleep -Milliseconds 100 }
  $ok = Select-String -Quiet 'first page' $log
  Write-Host "RUN $n $m ok=$ok"
  if ($n -le 5 -or -not $ok -or $m -eq 'window') { Get-Content $log | Select-Object -First 14 | Write-Host }
  if (-not $ok) { $hung[$m]++ }
  $a.CloseMainWindow() | Out-Null
  if (-not $a.WaitForExit(8000)) { Write-Host "NOCLOSE $n"; $a.Kill() }
  Start-Sleep -Milliseconds 700
}
$hung.GetEnumerator() | ForEach-Object { Write-Host "HUNG $($_.Key) $($_.Value)" }
Write-Host 'X DONE'
