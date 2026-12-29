param([int]$Copy)
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$env:OPENSEARCH_LOOK_INSIDE = '1'
[System.Windows.Forms.SendKeys]::SendWait('+')
foreach ($n in 1..45) {
  $log = "x$n.txt"; $type = $n % 3 -eq 1
  $a = Start-Process target/debug/opensearch-browser.exe -PassThru -RedirectStandardError $log
  $w = [System.Diagnostics.Stopwatch]::StartNew()
  while ($w.Elapsed.TotalSeconds -lt 30 -and -not (Select-String -Quiet 'window shown' $log)) { Start-Sleep -Milliseconds 30 }
  $sent = @([int]$w.ElapsedMilliseconds)
  if ($type) {
    Start-Sleep -Milliseconds 200
    foreach ($k in '^l', '^a', 'example.com', '{ENTER}') { [System.Windows.Forms.SendKeys]::SendWait($k); $sent += [int]$w.ElapsedMilliseconds; Start-Sleep -Milliseconds 100 }
    for ($i = 0; $i -lt 100 -and $a.MainWindowTitle -notmatch 'Example'; $i++) { Start-Sleep -Milliseconds 200; $a.Refresh() }
    $ok = $a.MainWindowTitle -match 'Example'
  } else {
    while ($w.Elapsed.TotalSeconds -lt 25 -and -not (Select-String -Quiet 'first page' $log)) { Start-Sleep -Milliseconds 100 }
    $ok = Select-String -Quiet 'first page' $log
  }
  Write-Host "RUN $n type=$type ok=$ok total=$($w.ElapsedMilliseconds) sent=$sent title=$($a.MainWindowTitle)"
  if ($n -eq 1 -or -not $ok) { Get-Content $log | Select-Object -First 14 | Write-Host }
  Start-Sleep -Milliseconds 500
  $a.CloseMainWindow() | Out-Null
  if (-not $a.WaitForExit(10000)) { Write-Host "NOCLOSE $n"; $a.Kill() }
  Start-Sleep -Milliseconds 500
}
Write-Host 'X DONE'
