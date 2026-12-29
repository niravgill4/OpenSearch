# Starts the browser, uses it with the keyboard and checks what it leaves behind.
# Each step saves a picture in `screenshots`.
# A released browser does not let this script look into pages, so -Released leaves out the steps that
# need it. The check of every change does them.
# -Sites opens well-known websites at the Safest level instead, and says how each one did.
param([string]$Browser, [switch]$Released, [switch]$Sites)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices; using System.Text;
public static class Win {
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h, int x, int y, int w, int v, bool r);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, int[] r);
  [DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr h);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string kind, string title);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, uint x, uint y, uint d, UIntPtr e);
  public static void Drag(int x, int y, int dx, int dy) {
    SetCursorPos(x, y); System.Threading.Thread.Sleep(400); mouse_event(2,0,0,0,UIntPtr.Zero);
    for (int i = 1; i <= 20; i++) { System.Threading.Thread.Sleep(80); SetCursorPos(x + dx * i / 20, y + dy * i / 20); }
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
# Lets this script look into pages, which only a build for testing allows.
$env:OPENSEARCH_LOOK_INSIDE = '1'

$script:n = 0
function Shot([string]$name) {
  $script:n++
  $b = New-Object System.Drawing.Bitmap 1024, 768
  $g = [System.Drawing.Graphics]::FromImage($b); $g.CopyFromScreen(0, 0, 0, 0, $b.Size)
  $b.Save((Join-Path (Get-Location) ("screenshots/{0:d2}-{1}.png" -f $script:n, $name))); $g.Dispose(); $b.Dispose()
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
  # A debug build also has a console, which the process may name as its main window.
  for ($i = 0; $i -lt 30 -and -not ($script:window = [Win]::FindWindow('Window Class', [NullString]::Value)).ToInt64(); $i++) { Start-Sleep 1 }
  Start-Sleep 5
  [Win]::MoveWindow($script:window, 0, 0, 1000, 740, $true) | Out-Null
  [Win]::SetForegroundWindow($script:window) | Out-Null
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

# What `$script` comes to in the page whose title or address has `$page` in it.
function Ask([string]$page, [string]$script) {
  $views = @(Get-Process msedgewebview2 -ErrorAction SilentlyContinue).Id
  $ports = @(Get-NetTCPConnection -State Listen -ErrorAction SilentlyContinue | Where-Object { $views -contains $_.OwningProcess } | ForEach-Object LocalPort | Sort-Object -Unique)
  $answer = (node .github/page.mjs ($ports -join ',') $page $script 2>&1 | Out-String).Trim()
  Write-Host "     $page says: $($answer.Substring(0, [math]::Min(300, $answer.Length)))"
  $answer
}
function Until([string]$page, [string]$script, [string]$pattern, [string]$what, [int]$tries = 15) {
  for ($i = 0; $i -lt $tries; $i++) { $answer = Ask $page $script; if ($answer -match $pattern) { return Pass $what }; Start-Sleep 3 }
  $script:failures += "$what (it says '$answer')"; Write-Host "FAIL $what"
}
# Clicks the first answer to the question above the page, which is the only black one.
function Agree([string]$what) {
  $b = New-Object System.Drawing.Bitmap 1000, 300
  $g = [System.Drawing.Graphics]::FromImage($b); $g.CopyFromScreen(0, 0, 0, 0, $b.Size); $g.Dispose()
  for ($y = 70; $y -lt 260; $y += 4) { for ($x = 40; $x -lt 960; $x += 3) {
    $before = $b.GetPixel($x - 14, $y)
    if ($before.R -gt 200 -and $before.G -gt 90 -and $before.B -lt 120 -and -not (0, 4, 8 | Where-Object { $p = $b.GetPixel($x + $_, $y); $p.R -gt 40 -or $p.G -gt 40 -or $p.B -gt 45 })) {
      [Win]::Click($x + 12, $y + 6); Start-Sleep 3; return
    }
  } }
  $script:failures += "$what (there was no question)"; Write-Host "FAIL $what : no question"
}

# Connections of the browser and everything it started, other than those within this computer.
function Outside {
  $all = Get-CimInstance Win32_Process
  $ids = @($script:app.Id)
  do { $before = $ids.Count; $ids = @($ids + ($all | Where-Object { $ids -contains $_.ParentProcessId }).ProcessId | Where-Object { $_ } | Sort-Object -Unique) } while ($ids.Count -gt $before)
  Get-NetTCPConnection -ErrorAction SilentlyContinue |
    Where-Object { $ids -contains $_.OwningProcess -and $_.RemoteAddress -notin '127.0.0.1', '::1', '0.0.0.0', '::' } |
    ForEach-Object { "$($_.RemoteAddress):$($_.RemotePort) by $((Get-Process -Id $_.OwningProcess).ProcessName)" }
}

# A small sheet of every picture, in the log for readers who cannot download the pictures.
function Show-Pictures {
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
}
function Set-Level([string]$level) { Go 'opensearch://settings' 3; Ask 'Settings' "osSend('set_sec:$level')" | Out-Null; Start-Sleep 2 }

if ($Sites) {
  Start-Browser
  Set-Level 'safest'
  # Websites answer build machines differently from people, so this only reports.
  $list = 'https://www.google.com/search?q=tides', 'https://accounts.google.com/', 'https://www.youtube.com/watch?v=aqz-KE-bpKQ',
    'https://www.google.com/maps/@51.5,-0.12,14z', 'https://github.com/rust-lang/rust', 'https://www.reddit.com/', 'https://x.com/',
    'https://www.amazon.com/', 'https://www.netflix.com/login', 'https://discord.com/login', 'https://open.spotify.com/',
    'https://www.twitch.tv/', 'https://www.figma.com/', 'https://squoosh.app/', 'https://www.photopea.com/', 'https://chatgpt.com/',
    'https://login.microsoftonline.com/', 'https://www.paypal.com/signin', 'https://www.openstreetmap.org/', 'https://www.bbc.com/',
    'https://bitmovin.com/demos/drm/', 'https://webglsamples.org/aquarium/aquarium.html', 'https://meet.google.com/', 'https://www.linkedin.com/', 'https://stripe.com/'
  $tell = "(async () => { const v = document.querySelector('video'); const t = v?.currentTime; await new Promise(r => setTimeout(r, 1500)); return JSON.stringify({ title: document.title.slice(0, 60), words: document.body.innerText.split(/\s+/).length, controls: document.querySelectorAll('button,input,a').length, canvas: document.querySelectorAll('canvas').length, video: v ? (v.currentTime > t ? 'plays' : 'still ' + v.readyState) : '', text: document.body.innerText.replace(/\s+/g, ' ').slice(0, 90) }) })()"
  foreach ($site in $list) {
    Go $site 13
    $name = ([uri]$site).Host
    Write-Host "SITE $name"
    Ask ([regex]::Escape(($name -replace '^(www|open|login|accounts)\.', ''))) $tell | Out-Null
    Shot $name
  }
  Show-Pictures
  $app.CloseMainWindow() | Out-Null
  exit 0
}

# The window must not stand still while WebView2 starts, which takes seconds the first time. The
# first start opens a website meanwhile.
# The browser says how long things took only when it is not a released one.
# The first key sent takes seconds, so send one that does nothing before.
[System.Windows.Forms.SendKeys]::SendWait('+')
foreach ($run in 1..5 | Where-Object { -not $Released }) {
  $log = "screenshots/errors-start$run.txt"
  $script:app = Start-Process $Browser -PassThru -RedirectStandardError $log
  $wait = [System.Diagnostics.Stopwatch]::StartNew()
  while ($wait.Elapsed.TotalSeconds -lt 30 -and -not (Select-String -Quiet 'window shown' $log)) { Start-Sleep -Milliseconds 100 }
  $end = 'first page'
  if ($run -eq 1) { $end = 'make a Web view'; Start-Sleep -Milliseconds 300; Shot 'start'; Go 'example.com' 0.5; Shot 'start-website' }
  while ($wait.Elapsed.TotalSeconds -lt 40 -and -not (Select-String -Quiet $end $log)) { Start-Sleep -Milliseconds 300 }
  if ($run -eq 1) { Start-Sleep 5; Shot 'start-website-later'; Expect 'Example Domain' 'a website opened while the browser starts' }
  Write-Host "start ${run}:"; Get-Content $log | Select-Object -First 9 | Write-Host
  $still = Select-String 'stood still to make a (Own|Web) view: (\d+) ms' $log | Select-Object -First 1
  if ($still -and [int]$still.Matches[0].Groups[2].Value -lt 4000) { Pass "start $run did not stand still" }
  else { $script:failures += "start $run stood still"; Write-Host "FAIL start $run stood still" }
  $script:app.Refresh(); $script:app.CloseMainWindow() | Out-Null
  if (-not $script:app.WaitForExit(20000)) { $script:failures += "start $run did not close"; $script:app.Kill() }
  Start-Sleep 1
}
Start-Browser; Shot 'home'; Start-Sleep 10; Shot 'home-later'
# vctip reports how the Visual Studio compiler of this build machine is used. The build starts it, and
# Windows can have given its parent's number to a program of the browser since.
$early = @(Outside | Where-Object { $_ -notmatch ' by vctip$' })
if ($early) { $failures += "it contacted $($early -join ', ') before anything was opened" } else { Pass 'nothing is contacted before the user asks' }

# The window has no system frame, so it moves, resizes and fills the screen by itself.
function Place { $r = [int[]]::new(4); [Win]::GetWindowRect($script:window, $r) | Out-Null; "$($r[0]),$($r[1]) $($r[2] - $r[0])x$($r[3] - $r[1])" }
function Check([bool]$good, [string]$what) {
  if ($good) { Write-Host "ok   $what : $(Place)" } else { $script:failures += "$what (the window is at $(Place))"; Write-Host "FAIL $what : $(Place)" }
}
[Win]::Drag(997, 400, -100, 0); Check ((Place) -match '^0,0 (89\d|90\d)x740$') 'the right edge resizes the window'
[Win]::MoveWindow($window, 0, 0, 1000, 740, $true) | Out-Null; Start-Sleep 1
[Win]::Drag(600, 25, 24, 60); Check ((Place) -match '^[1-9]\d?,[1-9]\d? 1000x740$') 'the space beside the tabs moves the window'
[Win]::MoveWindow($window, 0, 0, 1000, 740, $true) | Out-Null; Start-Sleep 1
[Win]::Click(600, 25); Start-Sleep -Milliseconds 80; [Win]::Click(600, 25); Start-Sleep 2; Shot 'maximised'
$free = [System.Windows.Forms.Screen]::PrimaryScreen.WorkingArea
Write-Host "     the screen leaves $($free.X),$($free.Y) $($free.Width)x$($free.Height)"
Check ([Win]::IsZoomed($window)) 'two clicks beside the tabs maximise the window'
[Win]::Click(600, 25); Start-Sleep -Milliseconds 80; [Win]::Click(600, 25); Start-Sleep 2
Check (-not [Win]::IsZoomed($window)) 'two more restore it'
[Win]::MoveWindow($window, 0, 0, 1000, 740, $true) | Out-Null; Start-Sleep 1

Go 'https://example.com/'; Shot 'website'; Expect 'Example Domain' 'a website opens'
Go 'https://www.rust-lang.org/' 10; Shot 'second-website'; Expect 'Rust' 'a second website opens'
Send '%{LEFT}' 5; Shot 'back'; Expect 'Example Domain' 'Alt+Left goes back while a page has the keyboard'
$direct = @(Outside | Where-Object { $_ -match 'msedgewebview2' })
if ($direct) { $failures += "pages went round the proxy to $($direct -join ', ')" } else { Pass 'pages connect only through the proxy' }
Send '^t' 3; Shot 'new-tab'; Expect 'Home' 'Ctrl+T opens a tab'
# How long opening things takes is in the log of a build for testing.
foreach ($site in 'https://en.wikipedia.org/wiki/Tide', 'https://www.bbc.com/', 'https://github.com/rust-lang/rust') { Send '^t' 3; Go $site 9 }
Send '^w' 2; Send '^w' 2; Send '^w' 2
Go 'opensearch://index' 2
Send '{TAB}' 0.2
Go 'weather in dover' 8; Shot 'search'; Expect 'dover' 'a search opens'
Send '^{TAB}' 3; Shot 'other-tab'; Expect 'Example Domain' 'Ctrl+Tab returns to the first tab'
Go 'opensearch://vault' 3; Shot 'vault'; Expect 'Vault' 'the vault page opens'

foreach ($page in 'settings', 'passwords', 'memory', 'receipt', 'leaks', 'offline', 'import', 'nearby', 'personas', 'ask', 'assistant', 'model', 'addons', 'voice', 'age', 'mixnet') { Go "opensearch://$page" 1.5; Shot $page }

if (-not $Released) {
  # A vault, a passkey for a website that tests them, and a map.
  Go 'opensearch://vault' 3
  Ask 'Vault' "document.getElementById('pass').value = 'a passphrase for this check'; document.querySelector('form').requestSubmit()" | Out-Null
  Start-Sleep 12; Shot 'vault-made'
  # The website is not ours and sometimes does not answer at once.
  for ($i = 0; $i -lt 4; $i++) {
    Go 'https://webauthn.io/' 10
    if ((Ask 'webauthn.io' "document.querySelector('button') ? 'loaded' : 'not loaded'") -eq 'loaded') { break }
    Start-Sleep 20
  }
  $press = "(name) => [...document.querySelectorAll('button')].find(b => b.textContent.trim().toLowerCase().startsWith(name)).click()"
  $name = "check$(Get-Random)"
  Ask 'webauthn.io' "(() => { const i = document.querySelector('input[type=text], input:not([type])'); i.value = '$name'; i.dispatchEvent(new Event('input', { bubbles: true })); ($press)('register') })()" | Out-Null
  Start-Sleep 4; Shot 'passkey-new'; Agree 'a website can make a passkey'; Shot 'passkey-made'
  Until 'webauthn.io' 'document.body.innerText' 'Success' 'a website accepts a passkey from the vault' 5
  Ask 'webauthn.io' "($press)('authenticate')" | Out-Null
  Start-Sleep 4; Shot 'passkey-asked'; Agree 'a website can ask for a passkey'; Start-Sleep 5; Shot 'passkey-used'
  Until 'webauthn.io' 'location.pathname + document.body.innerText' '/profile|logged in|authenticated' 'the passkey signs in' 5

  Go 'opensearch://offline' 3
  Ask 'offline' "(() => { const f = document.querySelector('form[data-send-all^=map_save]'); f.place.value = 'Lisbon'; f.size.value = 'town'; f.requestSubmit() })()" | Out-Null
  Until 'offline' 'document.body.innerText' 'Saved the map of Lisbon' 'a map is saved' 40
  Ask 'offline' "[...document.querySelectorAll('a')].find(a => /Lisbon/.test(a.textContent)).click()" | Out-Null
  Start-Sleep 6; Shot 'map'

  # The Safest level: scripts run without being compiled, and websites still work.
  Set-Level 'safest'
  Go 'https://example.com/' 8
  $lines = @(Get-CimInstance Win32_Process -Filter "Name = 'msedgewebview2.exe'" | Where-Object { $_.CommandLine -match 'type=renderer' -and $_.CommandLine -match '--jitless' })
  if ($lines) { Pass 'Safest runs scripts without compiling them' } else { $failures += 'Safest runs scripts without compiling them (no page was started that way)' }
  # A module whose `f` adds up the numbers to its argument.
  $wasm = "(async () => { const bytes = [0,97,115,109,1,0,0,0,1,6,1,96,1,127,1,127,3,2,1,0,7,5,1,1,102,0,0,10,27,1,25,1,1,127,3,64,32,1,32,0,106,33,1,32,0,65,1,107,34,0,13,0,11,32,1,11]; const t = performance.now(); const { instance } = await WebAssembly.instantiate(new Uint8Array(bytes)); return 'adds up to ' + instance.exports.f(1000) + ' in ' + Math.round(performance.now() - t) + ' ms' })()"
  Until 'example.com' $wasm 'adds up to 500500' 'WebAssembly works at Safest' 3
  Until 'example.com' "(() => { const g = document.createElement('canvas').getContext('webgl'); const e = g.getExtension('WEBGL_debug_renderer_info'); return e ? g.getParameter(e.UNMASKED_RENDERER_WEBGL) : 'drawn, card not told' })()" 'UHD Graphics Direct3D11 vs_5_0|not told' '3D graphics work and hide the graphics card' 3
  Ask 'example.com' "(async () => { let s = 0; const t = performance.now(); for (let i = 0; i < 3e7; i++) s = (s + i * 7) | 0; const js = Math.round(performance.now() - t); const has = async (k) => { try { await navigator.requestMediaKeySystemAccess(k, [{ initDataTypes: ['cenc'], videoCapabilities: [{ contentType: 'video/mp4; codecs=\u0022avc1.42E01E\u0022' }] }]); return true } catch (e) { return String(e).slice(0, 60) } }; return JSON.stringify({ js, widevine: await has('com.widevine.alpha'), playready: await has('com.microsoft.playready.recommendation'), agent: navigator.userAgent, brands: navigator.userAgentData?.brands.map((b) => b.brand) }) })()" | Out-Null

  Until 'example.com' "navigator.requestMediaKeySystemAccess('com.widevine.alpha', [{ initDataTypes: ['cenc'], videoCapabilities: [{ contentType: 'video/mp4; codecs=\u0022avc1.42E01E\u0022' }] }]).then(() => 'can play', String)" '^can play$' 'protected films can play' 3
  # A window that a page opens, as signing in with another account does.
  Ask 'example.com' "addEventListener('message', (m) => { window.heard = m.data }); window.child = window.open('https://example.org/', 'signin', 'width=500,height=600'); child ? 'opened' : 'refused'" | Out-Null
  Start-Sleep 8; Shot 'window-of-a-page'
  Until 'example.org' "window.opener ? (opener.postMessage('signed in', '*'), 'joined') : 'alone'" '^joined$' 'a window opened by a page can talk to it' 3
  Until 'example.com' 'window.heard' '^signed in$' 'the page hears from its window' 3
  Ask 'example.org' "setTimeout(() => close(), 500), 'closing'" | Out-Null
  Start-Sleep 4; Shot 'window-closed'
  Until 'example.com' "String(child.closed) + document.visibilityState" '^truevisible$' 'the window closes and its page is shown again' 3
  Set-Level 'standard'
  Go 'opensearch://receipt' 3; Shot 'receipt-of-all'
  $told = Ask 'receipt' "[...document.querySelectorAll('td')].map((d) => d.innerText.trim()).filter((t) => /microsoft|skype|msedge|127\.0\.0\.1/i.test(t)).join()"
  if ($told -match 'microsoft|skype|msedge') { $failures += "the engine contacted its maker ($told)" } else { Pass 'the engine does not contact its maker' }

  # A window of Firefox's engine.
  Go 'opensearch://masked' 3; Shot 'masked'
  Ask 'masked' "(() => { document.getElementById('masked_open').value = 'example.com'; document.querySelector('form').requestSubmit() })()" | Out-Null
  Start-Sleep 25; Shot 'masked-window'
  $fox = @(Get-Process firefox -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowTitle -match 'Example Domain' })
  if ($fox) { Pass 'a masked window opens a website' } else { $failures += "a masked window opens a website (windows: $((Get-Process firefox -ErrorAction SilentlyContinue).MainWindowTitle -join ', '))" }
  $direct = @(Outside | Where-Object { $_ -match 'firefox' })
  if ($direct) { $failures += "the masked window went round the proxy to $($direct -join ', ')" } else { Pass 'the masked window connects only through the proxy' }
}

$sessions = Join-Path $env:TEMP 'opensearch_session_*'
if (-not (Test-Path $sessions)) { $failures += 'no session folder was found while running' }
$app.CloseMainWindow() | Out-Null
if (-not $app.WaitForExit(30000)) { $failures += 'the browser did not close'; $app.Kill() }
else { Write-Host "closed with $($app.ExitCode)" }
Start-Sleep 3
if (Get-Process firefox -ErrorAction SilentlyContinue) { $failures += 'a masked window was left open' } else { Pass 'masked windows close with the browser' }
if (Test-Path $sessions) { $failures += 'website data was left behind after closing' } else { Pass 'website data is deleted when the browser closes' }
Get-Content screenshots/errors-*.txt | Where-Object { $_ -notmatch '^timing: ' } | Select-Object -First 60
Write-Host '::group::How long things took'
Get-Content screenshots/errors-*.txt | Where-Object { $_ -match '^timing: ' } | Write-Host
Write-Host '::endgroup::'
Show-Pictures
if ($env:GITHUB_STEP_SUMMARY) {
  $lines = @('## What this build did on a new Windows computer', '', '| Check | Result |', '| --- | --- |')
  $lines += $passed | ForEach-Object { "| $_ | Passed |" }
  $lines += $failures | ForEach-Object { "| $_ | **Failed** |" }
  $lines -join "`n" | Add-Content $env:GITHUB_STEP_SUMMARY
}
if ($failures) { $failures | ForEach-Object { Write-Host "::error::$_" }; exit 1 }
