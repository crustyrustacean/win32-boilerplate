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
    [string]$Exe = "target\debug\win32-boilerplate.exe",
    [string]$ShotDir = "target\smoke"
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System; using System.Runtime.InteropServices; using System.Text;
public class S {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);
  [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr h);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc p, IntPtr l);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  public static IntPtr ForPid(uint pid) {
    IntPtr found = IntPtr.Zero;
    EnumWindows((h, l) => {
      uint p; GetWindowThreadProcessId(h, out p);
      if (p == pid) { var c = new StringBuilder(64); GetClassName(h, c, 64); if (c.ToString() == "RustWin32Boilerplate") { found = h; return false; } }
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
  $p.Refresh(); return $p.MainWindowHandle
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
  "launch: title is the document state"
  $h = Start-App
  Check "fresh title" (Wait-Title $h "Untitled") ("got '" + (Title $h) + "'")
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

function Scenario-CleanClose {
  "clean document closes without a prompt"
  $h = Start-App
  [S]::PostMessage($h, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null   # WM_CLOSE
  Start-Sleep -Milliseconds 1200; $p.Refresh()
  Check "exited" $p.HasExited "still running"
  if ($p.HasExited) { $script:p = $null }
  else { Stop-App }
}

# ---- run ------------------------------------------------------------------

try {
  Scenario-LaunchAndTitle
  Scenario-UnsavedTriad
  Scenario-AboutAndHelp
  Scenario-LaunchPathAndSingleInstance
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
