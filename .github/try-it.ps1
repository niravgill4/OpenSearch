# Starts the browser, uses it with the keyboard and checks what it leaves behind.
# Each step saves a picture in `screenshots`.
param([string]$Browser)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices; using System.Text;
public static class Win {
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h, int x, int y, int w, int v, bool r);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, int[] r);
  [DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr h);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(long p);
  [DllImport("user32.dll")] public static extern IntPtr GetAncestor(IntPtr h, uint f);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder b, int n);
  public static string About(IntPtr h) { var b = new StringBuilder(200); GetClassName(h, b, 200); return h + " " + b; }
  public static string At(int x, int y) { var h = WindowFromPoint(((long)y << 32) | (uint)x); return "at " + x + "," + y + ": " + About(h) + " in " + About(GetAncestor(h, 2)) + "; in front: " + About(GetForegroundWindow()); }
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, uint x, uint y, uint d, UIntPtr e);
  public static void Drag(int x, int y, int dx, int dy) {
    SetCursorPos(x, y); System.Threading.Thread.Sleep(400); mouse_event(2,0,0,0,UIntPtr.Zero);
    for (int i = 1; i <= 10; i++) { System.Threading.Thread.Sleep(60); SetCursorPos(x + dx * i / 10, y + dy * i / 10); }
    System.Threading.Thread.Sleep(300); mouse_event(4,0,0,0,UIntPtr.Zero); System.Threading.Thread.Sleep(700);
  }
  public static void Click(int x, int y) { SetCursorPos(x, y); mouse_event(2,0,0,0,UIntPtr.Zero); mouse_event(4,0,0,0,UIntPtr.Zero); }
}
'@

New-Item -ItemType Directory -Force screenshots | Out-Null
$data = Join-Path $env:RUNNER_TEMP 'os-data'
$notes = Join-Path $env:RUNNER_TEMP 'os-notes'
New-Item -ItemType Directory -Force $data, $notes | Out-Null
Set-Content (Join-Path $notes 'tides.md') 'High water at Dover is at four in the morning.'
Set-Content (Join-Path $data '.opensearch.onboarded') '1'
$env:OPENSEARCH_DATA = $data
$env:RUST_BACKTRACE = '1'

$script:n = 0
function Shot([string]$name) {
  $script:n++
  $b = New-Object System.Drawing.Bitmap 1024, 768
  $g = [System.Drawing.Graphics]::FromImage($b); $g.CopyFromScreen(0, 0, 0, 0, $b.Size)
  $b.Save((Join-Path (Get-Location) ("screenshots/{0:d2}-{1}.png" -f $script:n, $name))); $g.Dispose(); $b.Dispose()
}
# TEMPORARY: the picture in the log, where it can be read without the artifact.
function Show([string]$name) {
  $b = New-Object System.Drawing.Bitmap 1024, 768
  $g = [System.Drawing.Graphics]::FromImage($b); $g.CopyFromScreen(0, 0, 0, 0, $b.Size)
  $m = New-Object System.IO.MemoryStream; $b.Save($m, [System.Drawing.Imaging.ImageFormat]::Jpeg)
  $t = [Convert]::ToBase64String($m.ToArray())
  for ($i = 0; $i -lt $t.Length; $i += 4000) { Write-Host "PIC $name $($t.Substring($i, [Math]::Min(4000, $t.Length - $i)))" }
}
function Start-Browser {
  $script:app = Start-Process $Browser -PassThru -RedirectStandardError "screenshots/errors-$([guid]::NewGuid().ToString('N').Substring(0,4)).txt"
  for ($i = 0; $i -lt 60 -and $script:app.MainWindowHandle -eq 0; $i++) { Start-Sleep 1; $script:app.Refresh() }
  if ($script:app.HasExited -or $script:app.MainWindowHandle -eq 0) {
    Shot 'no-window'
    Get-Content screenshots/errors-*.txt | Select-Object -First 60 | Write-Host
    Get-Process | Where-Object { $_.MainWindowTitle } | Format-Table Id, ProcessName, MainWindowTitle | Out-String | Write-Host
    $state = if ($script:app.HasExited) { "it stopped with code $($script:app.ExitCode)" } else { "it is still running, using $($script:app.CPU) seconds of processor time" }
    throw "The browser did not open a window: $state."
  }
  [Win]::MoveWindow($script:app.MainWindowHandle, 0, 0, 1000, 740, $true) | Out-Null
  [Win]::SetForegroundWindow($script:app.MainWindowHandle) | Out-Null
  Start-Sleep 5
}
function Send([string]$keys, [double]$wait = 1) {
  [System.Windows.Forms.SendKeys]::SendWait($keys); Start-Sleep $wait
  $script:app.Refresh(); if ($script:app.HasExited) { throw "The browser stopped after '$keys' ($($script:app.ExitCode))." }
}
function Go([string]$address, [double]$wait = 6) { Send '^l' 0.7; Send '^a' 0.3; Send "$address{ENTER}" $wait }
function Title { $script:app.Refresh(); $script:app.MainWindowTitle }
function Expect([string]$pattern, [string]$what) {
  $title = Title
  if ($title -notmatch $pattern) { $script:failures += "$what (the window is called '$title')" ; Write-Host "FAIL $what : $title" } else { Pass $what }
}
$script:failures = @()
$script:passed = @()
function Pass([string]$what) { $script:passed += $what; Write-Host "ok   $what" }

# Connections of the browser and everything it started, other than those within this computer.
function Outside {
  $all = Get-CimInstance Win32_Process
  $ids = @($script:app.Id)
  do { $before = $ids.Count; $ids = @($ids + ($all | Where-Object { $ids -contains $_.ParentProcessId }).ProcessId | Where-Object { $_ } | Sort-Object -Unique) } while ($ids.Count -gt $before)
  Get-NetTCPConnection -ErrorAction SilentlyContinue |
    Where-Object { $ids -contains $_.OwningProcess -and $_.RemoteAddress -notin '127.0.0.1', '::1', '0.0.0.0', '::' } |
    ForEach-Object { "$($_.RemoteAddress):$($_.RemotePort) by $((Get-Process -Id $_.OwningProcess).ProcessName)" }
}

Start-Browser; Shot 'home'; Start-Sleep 10; Shot 'home-later'
$early = @(Outside)
if ($early) { $failures += "it contacted $($early -join ', ') before anything was opened" } else { Pass 'nothing is contacted before the user asks' }

# The window has no system frame, so it moves, resizes and fills the screen by itself.
function Place { $r = [int[]]::new(4); [Win]::GetWindowRect($script:app.MainWindowHandle, $r) | Out-Null; "$($r[0]),$($r[1]) $($r[2] - $r[0])x$($r[3] - $r[1])" }
function Check([bool]$good, [string]$what) {
  if ($good) { Write-Host "ok   $what : $(Place)" } else { $script:failures += "$what (the window is at $(Place))"; Write-Host "FAIL $what : $(Place)" }
}
$window = $app.MainWindowHandle
Write-Host "browser $window; $([Win]::At(600, 25)); $([Win]::At(500, 400))"; Show 'home'
[Win]::Drag(600, 25, 15, 20); Write-Host ([Win]::At(600, 25)); Show 'dragged'; Check ((Place) -eq '15,20 1000x740') 'the space beside the tabs moves the window'
[Win]::MoveWindow($window, 0, 0, 1000, 740, $true) | Out-Null; Start-Sleep 1
[Win]::Drag(997, 400, -100, 0); Check ((Place) -match '^0,0 (89\d|90\d)x740$') 'the right edge resizes the window'
[Win]::MoveWindow($window, 0, 0, 1000, 740, $true) | Out-Null; Start-Sleep 1
[Win]::Click(600, 25); Start-Sleep -Milliseconds 80; [Win]::Click(600, 25); Start-Sleep 2; Shot 'maximised'; Show 'maximised'
$free = [System.Windows.Forms.Screen]::PrimaryScreen.WorkingArea
Write-Host "     the screen leaves $($free.X),$($free.Y) $($free.Width)x$($free.Height)"
Check ([Win]::IsZoomed($window)) 'two clicks beside the tabs maximise the window'
[Win]::Click(600, 25); Start-Sleep -Milliseconds 80; [Win]::Click(600, 25); Start-Sleep 2
Check (-not [Win]::IsZoomed($window)) 'two more restore it'
[Win]::MoveWindow($window, 0, 0, 1000, 740, $true) | Out-Null; Start-Sleep 1

Go 'https://example.com/'; Shot 'website'; Show 'website'; Expect 'Example Domain' 'a website opens'
Go 'https://www.rust-lang.org/' 10; Shot 'second-website'; Expect 'Rust' 'a second website opens'
Send '%{LEFT}' 5; Shot 'back'; Expect 'Example Domain' 'Alt+Left goes back while a page has the keyboard'
$direct = @(Outside | Where-Object { $_ -match 'msedgewebview2' })
if ($direct) { $failures += "pages went round the proxy to $($direct -join ', ')" } else { Pass 'pages connect only through the proxy' }
Send '^t' 3; Shot 'new-tab'; Expect 'Home' 'Ctrl+T opens a tab'
Go 'opensearch://index' 2
Send '{TAB}' 0.2
Go 'weather in dover' 8; Shot 'search'; Expect 'dover' 'a search opens'
Send '^{TAB}' 3; Shot 'other-tab'; Expect 'Example Domain' 'Ctrl+Tab returns to the first tab'
Go 'opensearch://vault' 3; Shot 'vault'; Expect 'Vault' 'the vault page opens'

foreach ($page in 'settings', 'passwords', 'memory', 'receipt', 'leaks', 'offline', 'import', 'nearby', 'personas', 'ask', 'assistant', 'model', 'addons') { Go "opensearch://$page" 1.5; Shot $page }

$sessions = Join-Path $env:TEMP 'opensearch_session_*'
if (-not (Test-Path $sessions)) { $failures += 'no session folder was found while running' }
$app.CloseMainWindow() | Out-Null
if (-not $app.WaitForExit(30000)) { $failures += 'the browser did not close'; $app.Kill() }
else { Write-Host "closed with $($app.ExitCode)" }
Start-Sleep 3
if (Test-Path $sessions) { $failures += 'website data was left behind after closing' } else { Pass 'website data is deleted when the browser closes' }
Get-Content screenshots/errors-*.txt | Select-Object -First 60
# A small sheet of every picture, in the log for readers who cannot download the pictures.
$pictures = @(Get-ChildItem screenshots/*.png | Sort-Object Name)
$rows = [math]::Ceiling($pictures.Count / 5)
$sheet = New-Object System.Drawing.Bitmap 2000, ([int](300 * $rows))
$g = [System.Drawing.Graphics]::FromImage($sheet); $g.InterpolationMode = 'HighQualityBicubic'
for ($i = 0; $i -lt $pictures.Count; $i++) {
  $p = [System.Drawing.Image]::FromFile($pictures[$i].FullName)
  $g.DrawImage($p, 400 * ($i % 5), 300 * [math]::Floor($i / 5), 396, 297); $p.Dispose()
}
$g.Dispose()
$jpeg = [System.Drawing.Imaging.ImageCodecInfo]::GetImageEncoders() | Where-Object MimeType -eq 'image/jpeg'
$quality = New-Object System.Drawing.Imaging.EncoderParameters 1
$quality.Param[0] = New-Object System.Drawing.Imaging.EncoderParameter ([System.Drawing.Imaging.Encoder]::Quality), 60L
$sheet.Save((Join-Path (Get-Location) 'screenshots/sheet.jpg'), $jpeg, $quality); $sheet.Dispose()
$text = [Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path (Get-Location) 'screenshots/sheet.jpg')))
Write-Host '::group::Pictures as text'
for ($i = 0; $i -lt $text.Length; $i += 4000) { Write-Host "SHEET $($text.Substring($i, [math]::Min(4000, $text.Length - $i)))" }
Write-Host '::endgroup::'
if ($env:GITHUB_STEP_SUMMARY) {
  $lines = @('## What this build did on a new Windows computer', '', '| Check | Result |', '| --- | --- |')
  $lines += $passed | ForEach-Object { "| $_ | Passed |" }
  $lines += $failures | ForEach-Object { "| $_ | **Failed** |" }
  $lines -join "`n" | Add-Content $env:GITHUB_STEP_SUMMARY
}
if ($failures) { $failures | ForEach-Object { Write-Host "::error::$_" }; exit 1 }
