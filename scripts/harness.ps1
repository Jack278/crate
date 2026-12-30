# Runs Crate on a disposable Windows machine and records what happens.
#
# It ends Explorer and changes the shell setting, so never run it on a computer
# you care about. Use a virtual machine that you can throw away.

param(
    [Parameter(Mandatory)] [string] $Bin,
    [string] $Out = "harness",
    [switch] $Disposable
)

if (-not $Disposable) {
    throw "This script ends Explorer. Add -Disposable to confirm this machine is a throwaway."
}

$ErrorActionPreference = "Continue"
$Bin = (Resolve-Path $Bin).Path
New-Item -ItemType Directory -Force $Out | Out-Null
$Out = (Resolve-Path $Out).Path
$logs = "$env:LOCALAPPDATA\Crate\logs"
$winlogon = "HKCU:\Software\Microsoft\Windows NT\CurrentVersion\Winlogon"
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type @"
using System; using System.Runtime.InteropServices;
public static class Native {
  [DllImport("user32.dll")] public static extern void keybd_event(byte k, byte s, uint f, UIntPtr x);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, uint d, UIntPtr e);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] static extern IntPtr GetTopWindow(IntPtr h);
  [DllImport("user32.dll")] static extern IntPtr GetWindow(IntPtr h, uint c);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr h, System.Text.StringBuilder s, int n);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr h, System.Text.StringBuilder s, int n);
  [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr h, int a, out int v, int n);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern bool SystemParametersInfo(uint a, uint p, string v, uint f);
  [DllImport("user32.dll")] static extern bool ShowWindow(IntPtr h, int c);
  [DllImport("user32.dll")] static extern short VkKeyScan(char c);
  [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
  struct RECT { public int L, T, R, B; }
  public static string Front() { var c = new System.Text.StringBuilder(99); GetClassName(GetForegroundWindow(), c, 99); return c.ToString(); }
  [DllImport("user32.dll")] static extern IntPtr GetKeyboardLayout(uint t);
  public static string Layout() { return string.Format("layout {0:x}, n is {1:x}, ctrl {2:x}", GetKeyboardLayout(0).ToInt64(), VkKeyScan('n'), GetAsyncKeyState(0x11)); }
  [DllImport("user32.dll")] static extern short GetAsyncKeyState(int k);
  public static void Type(string text) {
    foreach (char ch in text) {
      short k = VkKeyScan(ch); bool shift = (k & 0x100) != 0;
      if (shift) keybd_event(0x10, 0, 0, UIntPtr.Zero);
      keybd_event((byte)k, 0, 0, UIntPtr.Zero); keybd_event((byte)k, 0, 2, UIntPtr.Zero);
      if (shift) keybd_event(0x10, 0, 2, UIntPtr.Zero);
      System.Threading.Thread.Sleep(60);
    }
  }
  // Clear the screen without touching Crate.
  public static void MinimiseAll() {
    for (IntPtr h = GetTopWindow(IntPtr.Zero); h != IntPtr.Zero; h = GetWindow(h, 2)) {
      var c = new System.Text.StringBuilder(99); GetClassName(h, c, 99);
      var t = new System.Text.StringBuilder(9); GetWindowText(h, t, 9);
      if (IsWindowVisible(h) && t.Length > 0 && !c.ToString().StartsWith("Crate")) ShowWindow(h, 6);
    }
  }
  // Visible windows, front to back.
  public static string Windows() {
    var all = new System.Text.StringBuilder();
    for (IntPtr h = GetTopWindow(IntPtr.Zero); h != IntPtr.Zero; h = GetWindow(h, 2)) {
      int cloaked = 0; RECT r;
      if (!IsWindowVisible(h)) continue;
      DwmGetWindowAttribute(h, 14, out cloaked, 4);
      GetWindowRect(h, out r);
      if (cloaked != 0 || r.R <= r.L || r.B <= r.T) continue;
      var c = new System.Text.StringBuilder(99); GetClassName(h, c, 99);
      var t = new System.Text.StringBuilder(60); GetWindowText(h, t, 60);
      all.AppendFormat("{0} [{1}] {2},{3} {4}x{5}\n", c, t, r.L, r.T, r.R - r.L, r.B - r.T);
    }
    return all.ToString();
  }
}
"@
[Native]::SetProcessDPIAware() | Out-Null

function Section($name) { "`n== $name" | Tee-Object -Append "$Out\report.txt" }
function Record { process { "$_" | Tee-Object -Append "$Out\report.txt" } }
function Shot($name) {
    try {
        $b = [System.Windows.Forms.SystemInformation]::VirtualScreen
        $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
        $bmp.Save("$Out\$name.png")
    } catch { "screenshot $name failed: $_" | Record }
}
function Keys([byte[]] $keys) {
    foreach ($k in $keys) { [Native]::keybd_event($k, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 30 }
    [array]::Reverse($keys)
    foreach ($k in $keys) { [Native]::keybd_event($k, 0, 2, [UIntPtr]::Zero); Start-Sleep -Milliseconds 30 }
}
function Click($x, $y, [switch] $Right) {
    [Native]::SetCursorPos($x, $y) | Out-Null
    Start-Sleep -Milliseconds 200
    $down, $up = if ($Right) { 8, 16 } else { 2, 4 }
    [Native]::mouse_event($down, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 40
    [Native]::mouse_event($up, 0, 0, 0, [UIntPtr]::Zero)
}
function Drag($x1, $y1, $x2, $y2, $shot) {
    [Native]::SetCursorPos($x1, $y1) | Out-Null; Start-Sleep -Milliseconds 200
    [Native]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero)
    1..12 | ForEach-Object {
        [Native]::SetCursorPos($x1 + ($x2 - $x1) * $_ / 12, $y1 + ($y2 - $y1) * $_ / 12) | Out-Null
        [Native]::mouse_event(1, 1, 0, 0, [UIntPtr]::Zero)
        Start-Sleep -Milliseconds 60
    }
    if ($shot) { Shot $shot }
    [Native]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep 1
}
function StopAll {
    Get-Process crate-* -ErrorAction SilentlyContinue | Stop-Process -Force
    Start-Sleep 1
}
function ShowLogs($name) {
    Section "logs: $name"
    Get-ChildItem $logs -Filter *.log -ErrorAction SilentlyContinue | ForEach-Object {
        "--- $($_.Name)" | Record
        Get-Content $_.FullName | Record
    }
    Remove-Item $logs -Recurse -Force -ErrorAction SilentlyContinue
}

# A plain dark look, so that screenshots contain nobody else's photographs.
$back = New-Object System.Drawing.Bitmap 1024, 768
$paint = [System.Drawing.Graphics]::FromImage($back)
$area = New-Object System.Drawing.Rectangle 0, 0, 1024, 768
$paint.FillRectangle((New-Object System.Drawing.Drawing2D.LinearGradientBrush $area, ([System.Drawing.Color]::FromArgb(41, 37, 36)), ([System.Drawing.Color]::FromArgb(154, 52, 18)), 35), $area)
$back.Save("$env:TEMP\harness-wallpaper.png")
[Native]::SystemParametersInfo(20, 0, "$env:TEMP\harness-wallpaper.png", 3) | Out-Null
$look = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"
Set-ItemProperty $look SystemUsesLightTheme 0 -Type DWord
Set-ItemProperty $look AppsUseLightTheme 0 -Type DWord

Section "machine"
Get-ComputerInfo OsName, OsVersion, OsArchitecture, CsProcessors | Format-List | Out-String | Record
"session $((Get-Process -Id $PID).SessionId), interactive $([Environment]::UserInteractive)" | Record
"screen $([System.Windows.Forms.SystemInformation]::VirtualScreen)" | Record
Get-Process explorer -ErrorAction SilentlyContinue | ForEach-Object { "explorer pid $($_.Id)" } | Record

# A new machine shows a full-screen "Choose privacy settings" page first.
$oobe = "HKLM:\SOFTWARE\Policies\Microsoft\Windows\OOBE"
New-Item -Force $oobe | Out-Null
Set-ItemProperty $oobe DisablePrivacyExperience 1 -Type DWord
foreach ($name in "WWAHost", "UserOOBEBroker", "CloudExperienceHostBroker", "CloudExperienceHost", "msoobe", "SystemSettings") {
    Get-Process $name -ErrorAction SilentlyContinue | ForEach-Object { "ending $($_.Name)" | Record; Stop-Process $_ -Force }
}
# Something on this machine keeps opening a WSL update prompt, which takes the
# focus. Run a program that ends at once in its place.
$wsl = "HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\wsl.exe"
New-Item -Force $wsl | Out-Null
Set-ItemProperty $wsl Debugger "$env:windir\System32\systray.exe"
Get-Process wsl, WindowsTerminal -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep 3
"windows, front to back:" | Record
[Native]::Windows() | Record

Section "probe under Explorer"
& "$Bin\crate-probe.exe" risks 2>&1 | Record
& "$Bin\crate-probe.exe" store 2>&1 | Record
Start-Sleep 3
Shot "01-explorer"

Section "import from Windows"
$own = "$env:LOCALAPPDATA\Crate"
$lists = "taskbar-pins", "start-pins", "tray" | ForEach-Object { "$own\$_.txt" }
# One icon that Windows shows and one that it hides, as it would write them.
$icons = "HKCU:\Control Panel\NotifyIconSettings"
New-Item -Force "$icons\1111", "$icons\2222" | Out-Null
Set-ItemProperty "$icons\1111" ExecutablePath "{6D809377-6AF0-444B-8957-A3773F02200E}\Shown\shown.exe"
Set-ItemProperty "$icons\1111" UID 7 -Type DWord
Set-ItemProperty "$icons\1111" IsPromoted 1 -Type DWord
Set-ItemProperty "$icons\2222" ExecutablePath "C:\Hidden\hidden.exe"
Set-ItemProperty "$icons\2222" UID 8 -Type DWord
& "$Bin\crate-setup.exe" import 2>&1 | Record
$lists | Where-Object { Test-Path $_ } | ForEach-Object { "--- $_" | Record; Get-Content $_ | Record }
"$(if ((Get-Content $lists[0] -ErrorAction SilentlyContinue) -match 'crate-files.exe') { 'PASS' } else { 'FAIL' }) taskbar pins copied, File Explorer as Crate's" | Record
"$(if (@(Get-Content $lists[1] -ErrorAction SilentlyContinue).Count -gt 0) { 'PASS' } else { 'FAIL' }) Start pins copied" | Record
$tray = @(Get-Content $lists[2] -ErrorAction SilentlyContinue)
"$(if ($tray -contains "+$env:ProgramFiles\Shown\shown.exe|7" -and $tray -contains '-C:\Hidden\hidden.exe|8') { 'PASS' } else { 'FAIL' }) tray icons copied" | Record

Section "alongside"
Start-Process notepad
Start-Process "$Bin\crate-shell-core.exe" -ArgumentList "--alongside"
Start-Sleep 8
Shot "02-alongside"
& "$Bin\crate-probe.exe" budget 20 2>&1 | Record
StopAll
ShowLogs "alongside"
# The checks below expect a new user.
Remove-Item ($lists + "$own\settings.txt") -ErrorAction SilentlyContinue

Section "shell mode, Explorer ended"
Set-ItemProperty "HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon" AutoRestartShell 0
New-Item -Force $winlogon | Out-Null
Set-ItemProperty $winlogon Shell "`"$Bin\crate-shell-core.exe`""
& taskkill /f /im explorer.exe 2>&1 | Record
Start-Sleep 2
Start-Process "$Bin\crate-shell-core.exe" -ArgumentList "--shell"
Start-Sleep 8
Shot "03-shell"
"windows, front to back:" | Record
[Native]::Windows() | Record
& "$Bin\crate-probe.exe" risks 2>&1 | Record
& "$Bin\crate-probe.exe" store 2>&1 | Record
Start-Sleep 3
Shot "04-shell-store"

foreach ($more in "extra", "features", "files") { . "$PSScriptRoot\harness-$more.ps1" }

Section "idle budget, 60 s"
Start-Sleep 20
& "$Bin\crate-probe.exe" budget 60 2>&1 | Record

& "$Bin\crate-probe.exe" index re 2>&1 | Record

Section "crash recovery"
1..5 | ForEach-Object {
    Get-Process crate-taskbar -ErrorAction SilentlyContinue | Stop-Process -Force
    Start-Sleep 3
}
Start-Sleep 5
"Shell value after recovery: [$((Get-ItemProperty $winlogon -ErrorAction SilentlyContinue).Shell)]" | Record
Get-Process explorer -ErrorAction SilentlyContinue | ForEach-Object { "explorer pid $($_.Id)" } | Record
Get-Process crate-* -ErrorAction SilentlyContinue | ForEach-Object { "still running: $($_.Name)" } | Record
Check "Explorer has its taskbar back" ([Native]::Windows() -match "(?m)^Shell_TrayWnd " -and -not (Get-Process ShellAppRuntime, crate-* -ErrorAction SilentlyContinue | Where-Object { $_.Name -like "crate-*" }))
Shot "90-recovered"
ShowLogs "shell"
StopAll

Section "uninstalling while Crate is the shell"
# As the installer would leave it. That one refuses to run as administrator.
$installed = "$env:LOCALAPPDATA\Programs\Crate"
New-Item -Force -ItemType Directory $installed | Out-Null
Copy-Item "$Bin\crate-*.exe" $installed
New-Item -Force $winlogon | Out-Null
Set-ItemProperty $winlogon Shell "`"$installed\crate-shell-core.exe`""
& taskkill /f /im explorer.exe 2>&1 | Record
Start-Sleep 2
Start-Process "$installed\crate-shell-core.exe" -ArgumentList "--shell"
Start-Sleep 8
Start-Process -Wait -WindowStyle Hidden "$installed\crate-setup.exe" -ArgumentList "remove", "--quiet"
Start-Sleep 5
Check "no program of Crate is left" (-not (Test-Path $installed))
Check "no settings of Crate are left" (-not (Test-Path "$env:LOCALAPPDATA\Crate") -and -not (Test-Path HKCU:\Software\Crate))
Check "the shell setting is gone" (-not (Get-ItemProperty $winlogon -ErrorAction SilentlyContinue).Shell)
Check "Explorer has its taskbar back after uninstalling" ([Native]::Windows() -match "(?m)^Shell_TrayWnd " -and -not (Get-Process crate-* -ErrorAction SilentlyContinue))
Shot "91-uninstalled"
