param([string]$First)
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$env:OPENSEARCH_LOOK_INSIDE = '1'
$env:X_THREAD = if ($First -eq 'window') { $null } else { $First }
$log = 'x.txt'
$a = Start-Process target/debug/opensearch-browser.exe -PassThru -RedirectStandardError $log
$w = [System.Diagnostics.Stopwatch]::StartNew()
while ($w.Elapsed.TotalSeconds -lt 30 -and -not (Select-String -Quiet 'window shown' $log)) { Start-Sleep -Milliseconds 100 }
Start-Sleep -Milliseconds 300
Write-Host "SENT begin $($w.ElapsedMilliseconds)"
foreach ($k in '^l', '^a', 'example.com{ENTER}') { [System.Windows.Forms.SendKeys]::SendWait($k); Write-Host "SENT $k $($w.ElapsedMilliseconds)"; Start-Sleep -Milliseconds 500 }
Start-Sleep 14
$a.Refresh(); Write-Host "TITLE $($a.MainWindowTitle)"
Get-Content $log | Select-Object -First 70 | Write-Host
$a.CloseMainWindow() | Out-Null; if (-not $a.WaitForExit(8000)) { Write-Host 'NOCLOSE'; $a.Kill() }
Write-Host 'X DONE'
