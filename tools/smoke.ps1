# ---------------------------------------------------------------------------
# smoke.ps1 - drive the real window, assert what the user would see.
#
# The windowless tests (cargo test) are why the sub-systems land without
# the app breaking; this is the other layer. Two bugs escaped the unit
# tests (a document that was never drawn, a command that was silently
# dropped) and both were only visible on the real window. Run it before a
# commit:
#
#   cargo build && powershell -NoProfile -ExecutionPolicy Bypass -File tools/smoke.ps1
#
# What it can see: the window TITLE (the app publishes name / dirty /
# busy there - app::title_text), dialog boxes by title, and the FILE the
# app writes on Save (so document content is checked by saving to a temp
# path and reading it back). It never looks at pixels: a screenshot is
# taken on failure for a human, never asserted on.
#
# Requires: Windows PowerShell 5.1 or pwsh, a visible desktop session.
# ---------------------------------------------------------------------------

param(
    # Both defaults derive from Cargo.toml's name, so a copied app has
    # ONE thing to change here: the window class, which must match
    # `CLASS` in src/win/instance.rs (and MUTEX, beside it).
    [string]$Exe,
    [string]$Class = "RustWin32Boilerplate",
    [string]$ShotDir = "target\smoke"
)
if (-not $Exe) {
    $crate = (Select-String -Path Cargo.toml -Pattern '^name = "(.+)"$' | Select-Object -First 1).Matches[0].Groups[1].Value
    $Exe = "target\release\$crate.exe"
}
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System; using System.Runtime.InteropServices; using System.Text;
public class S {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RECT r);
  [DllImport("user32.dll", EntryPoint = "GetClassLongPtrW")] public static extern IntPtr GetClassLongPtr(IntPtr hw, int index);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr LoadIcon(IntPtr hinst, IntPtr name);
  [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref POINT p);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint flags);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindowEx(IntPtr p, IntPtr a, string c, string t);
  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; public POINT(int x, int y) { X = x; Y = y; } }
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);
  [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr h);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc p, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumChildWindows(IntPtr hw, EnumProc cb, IntPtr l);
  [DllImport("user32.dll")] public static extern int GetDlgCtrlID(IntPtr hw);
  [DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "SendMessageW")] public static extern IntPtr SendMessageS(IntPtr hw, uint m, IntPtr w, string l);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  public static IntPtr ForPid(uint pid) {
    IntPtr found = IntPtr.Zero;
    EnumWindows((h, l) => {
      uint p; GetWindowThreadProcessId(h, out p);
      if (p == pid) { var c = new StringBuilder(64); GetClassName(h, c, 64); if (c.ToString() == "$Class") { found = h; return false; } }
      return true; }, IntPtr.Zero);
    return found;
  }
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
}
"@
[S]::SetProcessDPIAware() | Out-Null

$script:failures = 0
$script:p = $null

function Start-App {
  Start-AppWith @()
}
function Start-AppWith($argList) {
  $script:p = if ($argList.Count) { Start-Process -FilePath $Exe -ArgumentList $argList -PassThru -RedirectStandardError "$env:TEMP\smoke_err.txt" } else { Start-Process -FilePath $Exe -PassThru -RedirectStandardError "$env:TEMP\smoke_err.txt" }
  for ($i = 0; $i -lt 50; $i++) { $p.Refresh(); if ($p.MainWindowHandle -ne [IntPtr]::Zero) { break }; Start-Sleep -Milliseconds 100 }
  if ($p.MainWindowHandle -eq [IntPtr]::Zero) { throw "the window never appeared" }
  $p.Refresh(); $h = $p.MainWindowHandle
  Wait-Ready $h | Out-Null
  return $h
}
# The window is "ready" when its client rect is non-empty and has stopped
# changing. MainWindowHandle is non-zero the moment CreateWindowExW returns
# - before the first WM_SIZE and the first paint - and a capture taken then
# is of a window still being sized. [PAIN] #51: wait for the STATE you need
# (a stable rect), not for a handle to exist, and not a fixed sleep - the
# sleep that was enough yesterday is a race today.
function Wait-Ready($h) {
  $last = ""
  for ($i = 0; $i -lt 50; $i++) {
    $r = New-Object S+RECT; [S]::GetClientRect($h, [ref]$r) | Out-Null
    $now = "$($r.R - $r.L)x$($r.B - $r.T)"
    if ($now -ne "0x0" -and $now -eq $last) { return $true }
    $last = $now; Start-Sleep -Milliseconds 100
  }
  throw "the window never settled (client rect still $last)"
}
function Title($h) {
  $sb = New-Object System.Text.StringBuilder 256
  [S]::GetWindowText($h, $sb, 256) | Out-Null
  return $sb.ToString()
}
function Wait-Title($h, $expected) {
  for ($i = 0; $i -lt 60; $i++) { if ((Title $h) -eq $expected) { return $true }; Start-Sleep -Milliseconds 100 }
  return $false
}
function Wait-Dialog($title) {
  for ($i = 0; $i -lt 60; $i++) { $d = [S]::FindWindow("#32770", $title); if ($d -ne [IntPtr]::Zero) { return $d }; Start-Sleep -Milliseconds 100 }
  return [IntPtr]::Zero
}
function Wait-Gone($d) {
  for ($i = 0; $i -lt 60; $i++) { if (-not [S]::IsWindow($d)) { return $true }; Start-Sleep -Milliseconds 100 }
  return $false
}
# Menu ids are app::MENUS' flattened index + 1.
function Cmd($h, $id) { [S]::PostMessage($h, 0x111, [IntPtr]$id, [IntPtr]::Zero) | Out-Null }
function Answer($d, $id) { [S]::PostMessage($d, 0x111, [IntPtr]$id, [IntPtr]::Zero) | Out-Null }

function Check($name, $cond, $detail) {
  if ($cond) { "  ok    $name" } else { "  FAIL  $name  ($detail)"; $script:failures++ }
}
function Shot($h, $name) {
  try {
    New-Item -ItemType Directory -Force -Path $ShotDir | Out-Null
    [S]::SetForegroundWindow($h) | Out-Null; Start-Sleep -Milliseconds 300
    $r = New-Object S+RECT; [S]::GetWindowRect($h, [ref]$r) | Out-Null
    $bmp = New-Object System.Drawing.Bitmap ($r.R - $r.L), ($r.B - $r.T)
    $g = [System.Drawing.Graphics]::FromImage($bmp); $g.CopyFromScreen($r.L, $r.T, 0, 0, $bmp.Size)
    $bmp.Save((Join-Path $PWD "$ShotDir\$name.png")); $g.Dispose(); $bmp.Dispose()
  } catch { "  (screenshot failed: $_)" }
}
# The client area of `h` as a bitmap, and the screen point of a client point.
function Shot-Client($h, $name) {
  # PrintWindow with PW_RENDERFULLCONTENT (0x2) asks the window to render
  # itself, D2D content included, whatever is on top of it on screen - a
  # screen capture caught the terminal that was overlapping the app once.
  New-Item -ItemType Directory -Force -Path $ShotDir | Out-Null
  $r = New-Object S+RECT; [S]::GetClientRect($h, [ref]$r) | Out-Null
  # the window, not the client: PrintWindow gives the whole thing
  $w = New-Object S+RECT; [S]::GetWindowRect($h, [ref]$w) | Out-Null
  $bmp = New-Object System.Drawing.Bitmap ($w.R - $w.L), ($w.B - $w.T)
  $g = [System.Drawing.Graphics]::FromImage($bmp); $hdc = $g.GetHdc()
  [S]::PrintWindow($h, $hdc, 2) | Out-Null; $g.ReleaseHdc($hdc); $g.Dispose()
  $bmp.Save((Join-Path $PWD "$ShotDir\$name.png"))
  # crop to the client area: its top-left in window coordinates
  $o = New-Object S+POINT 0, 0; [S]::ClientToScreen($h, [ref]$o) | Out-Null
  $crop = New-Object System.Drawing.Rectangle ($o.X - $w.L), ($o.Y - $w.T), ($r.R - $r.L), ($r.B - $r.T)
  $client = $bmp.Clone($crop, $bmp.PixelFormat); $bmp.Dispose()
  return $client
}
# Is the pixel at CLIENT (x, y) within `tol` of (r, g, b)? D2D draws the
# marker as a hard-edged square, so the centre of the click is exact.
function Pixel-Is($bmp, $x, $y, $r, $g, $b, $tol) {
  $c = $bmp.GetPixel($x, $y)
  return ([Math]::Abs($c.R - $r) -le $tol -and [Math]::Abs($c.G - $g) -le $tol -and [Math]::Abs($c.B - $b) -le $tol)
}
function Stop-App {
  if ($script:p -and -not $script:p.HasExited) {
    [S]::PostMessage($script:p.MainWindowHandle, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
    Start-Sleep -Milliseconds 800
    if (-not $script:p.HasExited) { $script:p.Kill() }
  }
  $err = Get-Content "$env:TEMP\smoke_err.txt" -ErrorAction SilentlyContinue
  if ($err) { "  stderr:`n$err" }
}

# ---- the scenarios ---------------------------------------------------------

function Scenario-LaunchAndTitle {
  "launch: title is the document state, and the window has the app icon"
  $h = Start-App
  Check "fresh title" (Wait-Title $h "Untitled") ("got '" + (Title $h) + "'")
  # The icon is the CLASS's (WM_GETICON only reports window-level icons and
  # returns 0 here, by design - [PAIN] #48). Both sizes must be set, and
  # neither may be the system default: IDI_APPLICATION is 32512, loaded
  # with no instance. The icon here is the placeholder; the check is
  # that the RESOURCE PIPELINE works, so it still has teeth.
  $default = [S]::LoadIcon([IntPtr]::Zero, [IntPtr]32512)
  $big = [S]::GetClassLongPtr($h, -14); $small = [S]::GetClassLongPtr($h, -34)
  Check "the window class has a 32px icon, and it is ours" ($big -ne [IntPtr]::Zero -and $big -ne $default) "GCLP_HICON is $(if ($big -eq [IntPtr]::Zero) { 'null' } else { 'the system default' })"
  Check "the window class has a 16px icon, and it is ours" ($small -ne [IntPtr]::Zero -and $small -ne $default) "GCLP_HICONSM is $(if ($small -eq [IntPtr]::Zero) { 'null' } else { 'the system default' })"
  Cmd $h 4   # File > Fetch example
  # The busy title may be gone before the first poll (example.com is fast);
  # either it was seen, or the fetch already finished. Never "nothing happened".
  $busy = Wait-Title $h "Untitled* (fetching...)"
  Check "fetch is visible (busy or done)" ($busy -or (Title $h) -eq "Untitled*") ("got '" + (Title $h) + "'")
  Check "fetched title" (Wait-Title $h "Untitled*") ("got '" + (Title $h) + "'")
  Stop-App
}

function Scenario-UnsavedTriad {
  "unsaved changes: the triad, and reentrancy"
  $h = Start-App
  Cmd $h 4; Wait-Title $h "Untitled*" | Out-Null
  Cmd $h 1   # File > New -> must prompt
  $d = Wait-Dialog "Unsaved changes"
  Check "New prompts on a dirty document" ($d -ne [IntPtr]::Zero) "no dialog"
  if ($d -eq [IntPtr]::Zero) { Stop-App; return }
  # While the box is up, New and Open must both be refused (one question wins).
  Cmd $h 1; Cmd $h 2
  Start-Sleep -Milliseconds 700
  Check "second request refused while the box is up" ([S]::IsWindow($d)) "the box closed"
  Check "no Open dialog appeared" ([S]::FindWindow("#32770", "Open") -eq [IntPtr]::Zero) "an Open dialog"
  Answer $d 2   # Cancel (IDCANCEL)
  Check "Cancel closes the box" (Wait-Gone $d) "still open"
  Check "Cancel keeps the document" (Wait-Title $h "Untitled*") ("got '" + (Title $h) + "'")
  Cmd $h 1; $d = Wait-Dialog "Unsaved changes"
  Answer $d 7   # No (IDNO) = discard
  Check "No discards" (Wait-Title $h "Untitled") ("got '" + (Title $h) + "'")
  Stop-App
}

function Scenario-AboutAndHelp {
  "Help > About, and a pure command reaches the app"
  $h = Start-App
  $about = "About " + (Select-String -Path Cargo.toml -Pattern '^name = "(.+)"$' | Select-Object -First 1).Matches[0].Groups[1].Value
  Cmd $h 6   # Help > About...
  $d = Wait-Dialog $about
  Check "About box appears" ($d -ne [IntPtr]::Zero) "no dialog titled '$about'"
  if ($d -ne [IntPtr]::Zero) { Answer $d 1; Wait-Gone $d | Out-Null }
  Stop-App
}

function Scenario-LaunchPathAndSingleInstance {
  "a path on the command line, and one app / one window"
  $f1 = "$env:TEMP\smoke_one.txt"; Set-Content -Path $f1 -Value "first file" -NoNewline
  $f2 = "$env:TEMP\smoke_two.txt"; Set-Content -Path $f2 -Value "second file" -NoNewline
  try {
    $h = Start-AppWith @("`"$f1`"")
    Check "launch path opens the file" (Wait-Title $h "smoke_one.txt") ("got '" + (Title $h) + "'")
    # A second instance with ANOTHER path: it hands off and exits; the first shows the new file.
    $p2 = Start-Process -FilePath $Exe -ArgumentList "`"$f2`"" -PassThru
    $p2.WaitForExit(5000) | Out-Null
    Check "second instance exits" $p2.HasExited "still running"
    Check "the first window opened the handed-off file" (Wait-Title $h "smoke_two.txt") ("got '" + (Title $h) + "'")
    Check "the first window is the one still running" (-not $p.HasExited) "first exited"
    # A second instance with NO path: exits, changes nothing.
    $p3 = Start-Process -FilePath $Exe -PassThru
    $p3.WaitForExit(5000) | Out-Null
    Check "second instance without a path exits" $p3.HasExited "still running"
    Check "and the first is unchanged" ((Title $h) -eq "smoke_two.txt") ("got '" + (Title $h) + "'")
  } finally {
    Stop-App
    Remove-Item $f1, $f2 -ErrorAction SilentlyContinue
  }
}

# Types `path` into a Save As dialog's file-name box and presses Enter.
# The box is the dialog's first Edit (ComboBoxEx32 > ComboBox > Edit).
# The file dialog's file-name box, or Zero. WAITS for it to exist.
#
# The dialog window is findable the instant it appears, but the
# file-name box is not: the common dialog builds its shell band (address
# bar, search, file-name box) asynchronously, and while it does, the
# control id 1001 is a ToolbarWindow32 placeholder - WM_SETTEXT on it
# "works" (reads back fine) and writes nothing to disk. Only once the
# band settles is 1001 an Edit. So: poll for a control with a known id
# whose class is Edit, and give up after 6 s. No number of milliseconds
# is the right number; the thing itself is the signal. ([PAIN] #46.)
function FileBox-Edit($d) {
  for ($i = 0; $i -lt 60; $i++) {
    foreach ($id in 1148, 1001) {
      $script:fbEdit = [IntPtr]::Zero
      $cb = [S+EnumProc]{ param($hw, $l)
        if ([S]::GetDlgCtrlID($hw) -eq $id) {
          $c = New-Object System.Text.StringBuilder 64; [void][S]::GetClassName($hw, $c, 64)
          if ($c.ToString() -eq 'Edit') { $script:fbEdit = $hw; return $false }
        }
        return $true }
      [void][S]::EnumChildWindows($d, $cb, [IntPtr]::Zero)
      if ($script:fbEdit -ne [IntPtr]::Zero) { return $script:fbEdit }
    }
    Start-Sleep -Milliseconds 100
  }
  return [IntPtr]::Zero
}
# Answers a Save As dialog with a full path and OK, and WAITS for the
# dialog to close. Returns false if it would not.
#
# This used to type the path with SendKeys - real keystrokes to whatever
# window had focus - and the caller slept a fixed 900 ms. It worked only
# while the dialog's own focus happened to land on the file-name box, and
# the file-name box did not even EXIST for the first ~400 ms. [PAIN] #46.
function Save-As($d, $path) {
  foreach ($try in 1..3) {
    $e = FileBox-Edit $d
    if ($e -eq [IntPtr]::Zero) { break }
    [void][S]::SendMessageS($e, 0x000C, [IntPtr]::Zero, $path)   # WM_SETTEXT
    Start-Sleep -Milliseconds 300
    Answer $d 1                                                  # IDOK
    if (Wait-Gone $d) { return $true }
  }
  Answer $d 2   # give up: cancel rather than leave it hanging
  return $false
}
function Scenario-LayoutDoesNotLeak {
  "New forgets the previous file's BOM and line endings (issue #10)"
  $src = Join-Path $env:TEMP "smoke_bom.txt"
  $dst = Join-Path $env:TEMP "smoke_new.txt"
  [System.IO.File]::WriteAllBytes($src, [byte[]](0xEF,0xBB,0xBF) + [System.Text.Encoding]::UTF8.GetBytes("one`r`n"))
  Remove-Item $dst -ErrorAction SilentlyContinue
  $h = Start-AppWith "`"$src`""
  $null = Wait-Title $h "smoke_bom.txt"
  Cmd $h 1                                   # New (clean: no prompt)
  Start-Sleep -Milliseconds 400
  Cmd $h 3                                   # Save -> Save As (unnamed)
  $d = Wait-Dialog "Save As"
  Check "Save As appeared" ($d -ne [IntPtr]::Zero) "no dialog"
  if ($d -ne [IntPtr]::Zero) {
    $answered = Save-As $d $dst
    Check "Save As accepted the path" $answered "the dialog did not close"
    # The write lands after the dialog closes; wait for the file, not a number.
    $written = $false
    foreach ($i in 1..40) { if (Test-Path $dst) { $written = $true; break }; Start-Sleep -Milliseconds 100 }
    if ($written) {
      $b = [System.IO.File]::ReadAllBytes($dst)
      $bom = ($b.Length -ge 3 -and $b[0] -eq 0xEF -and $b[1] -eq 0xBB -and $b[2] -eq 0xBF)
      Check "the new file has no leaked BOM" (-not $bom) ("$($b.Length) bytes, BOM=$bom - the old file's BOM leaked")
    } else { Check "the new file was written" $false "Save As did not produce $dst" }
  }
  Remove-Item $src, $dst -ErrorAction SilentlyContinue
  Stop-App
}
function Scenario-IdleIsIdle {
  "an idle window paints nothing (no WM_PAINT storm)"
  $h = Start-App
  Start-Sleep -Milliseconds 800                 # let the first paint and any title settle
  $p.Refresh(); $t0 = $p.TotalProcessorTime.TotalMilliseconds
  Start-Sleep -Milliseconds 2000
  $p.Refresh(); $cpu = $p.TotalProcessorTime.TotalMilliseconds - $t0
  # A storming WM_PAINT loop is ~90 frames/s of D2D work: hundreds of ms
  # over 2 s. An idle app wakes for nothing: a few ms at most.
  Check "idle CPU under 2 s is negligible" ($cpu -lt 60) ("used $([Math]::Round($cpu)) ms of CPU while idle")
  Stop-App
}
function Scenario-CleanClose {
  "clean document closes without a prompt"
  $h = Start-App
  [S]::PostMessage($h, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null   # WM_CLOSE
  Start-Sleep -Milliseconds 1200; $p.Refresh()
  Check "exited" $p.HasExited "still running"
  if ($p.HasExited) { $script:p = $null }
  else { Stop-App }
}

function Scenario-ClickMarker {
  "the click marker lands where the click was (not 60 DIPs below)"
  $h = Start-App
  [S]::SetForegroundWindow($h) | Out-Null; Start-Sleep -Milliseconds 400
  # Client coordinates, in pixels, scaled for the window's DPI (the
  # harness is DPI-aware, so these are real pixels). Click at DIP (200, 150).
  $r = New-Object S+RECT; [S]::GetClientRect($h, [ref]$r) | Out-Null
  $wp = New-Object S+RECT; [S]::GetWindowRect($h, [ref]$wp) | Out-Null
  $cx = 200; $cy = 150
  $lp = [IntPtr](($cy -shl 16) -bor $cx)
  [S]::PostMessage($h, 0x201, [IntPtr]1, $lp) | Out-Null   # WM_LBUTTONDOWN, MK_LBUTTON
  Start-Sleep -Milliseconds 500
  $bmp = Shot-Client $h "click-marker"
  # The marker is a 2*MARKER_RADIUS-DIP square centred on the click.
  # Measure WHERE it is - scan a column through the click x and take the
  # gold run's centre - rather than sampling one pixel: at 125% the old
  # 60-DIP bug shifts by 75 px, and the window frame is ~72 px tall, so a
  # single-pixel check can be right for the wrong reason.
  $gold = { param($x, $y) Pixel-Is $bmp $x $y 255 215 0 12 }
  $top = -1; $bot = -1
  for ($y = 0; $y -lt $bmp.Height; $y++) { if (& $gold $cx $y) { if ($top -lt 0) { $top = $y }; $bot = $y } }
  $bmp.Dispose()
  $centre = if ($top -lt 0) { -1 } else { ($top + $bot) / 2 }
  Check "marker found" ($top -ge 0) "no marker colour in column $cx"
  Check "marker centred on the click (issue #9)" ([Math]::Abs($centre - $cy) -le 3) "marker centre at y=$centre, click at y=$cy"
  Check "marker NOT 60 DIPs below the click" ($top -lt 0 -or ($bot -lt ($cy + 60))) "the old offset is still there"
  Stop-App
}

# ---- run ------------------------------------------------------------------

try {
  Scenario-LaunchAndTitle
  Scenario-UnsavedTriad
  Scenario-AboutAndHelp
  Scenario-LaunchPathAndSingleInstance
  Scenario-ClickMarker
  Scenario-LayoutDoesNotLeak
  Scenario-IdleIsIdle
  Scenario-CleanClose
} catch {
  "  FAIL  harness error: $_"
  Shot ($script:p.MainWindowHandle) "error"
  $script:failures++
} finally {
  Stop-App
}
if ($script:failures -gt 0) { "`n$($script:failures) check(s) failed. Screenshots, if any: $ShotDir\"; exit 1 }
"`nall checks passed."
exit 0
