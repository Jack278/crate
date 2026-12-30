# Menus, tray programs, settings, folders and dragging, for harness.ps1, which
# loads this file after harness-extra.ps1 while Crate is the shell.

Add-Type @"
using System; using System.Runtime.InteropServices; using System.Text;
public static class Menus {
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr FindWindow(string c, string t);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] static extern IntPtr SendMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] static extern int GetMenuItemCount(IntPtr m);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetMenuString(IntPtr m, uint i, StringBuilder s, int n, uint f);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern uint RegisterWindowMessage(string s);
  [DllImport("user32.dll")] static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  // What the open menu says, or nothing if no menu is open. Crate's own menus
  // say it in their title. Those of other programs are normal Windows menus.
  public static string Open() {
    IntPtr own = FindWindow("Crate.Menu", null);
    if (own != IntPtr.Zero && IsWindowVisible(own)) {
      var t = new StringBuilder(2000); GetWindowText(own, t, 2000); return t.ToString();
    }
    IntPtr h = FindWindow("#32768", null);
    if (h == IntPtr.Zero || !IsWindowVisible(h)) return "";
    IntPtr m = SendMessage(h, 0x1E1, IntPtr.Zero, IntPtr.Zero);
    var all = new StringBuilder();
    for (int i = 0; i < GetMenuItemCount(m); i++) {
      var s = new StringBuilder(200); GetMenuString(m, (uint)i, s, 200, 0x400);
      all.Append(i == 0 ? "" : " | ").Append(s.Length == 0 ? "--" : s.ToString());
    }
    return all.ToString();
  }
  [DllImport("user32.dll")] static extern bool ClientToScreen(IntPtr h, ref System.Drawing.Point p);
  // Where an item of Crate's open menu is on the screen, or nothing.
  public static int[] Where(string item) {
    IntPtr own = FindWindow("Crate.Menu", null);
    int at = Array.IndexOf(Open().Split(new[] { " | " }, StringSplitOptions.None), item);
    if (own == IntPtr.Zero || at < 0) return null;
    long spot = SendMessage(own, RegisterWindowMessage("Crate.Menu.Where"), new IntPtr(at), IntPtr.Zero).ToInt64();
    var p = new System.Drawing.Point((int)(spot & 0xffff), (int)(spot >> 16));
    ClientToScreen(own, ref p);
    return new[] { p.X, p.Y };
  }
  public static void SettingsChanged() {
    PostMessage(new IntPtr(0xffff), RegisterWindowMessage("Crate.SettingsChanged"), IntPtr.Zero, IntPtr.Zero);
  }
}
"@ -ReferencedAssemblies System.Drawing

function Check($name, $good) { "$(if ($good) { 'PASS' } else { 'FAIL' }) $name" | Record }
# Right-click, take a picture, and report what the menu says.
function Menu($name, $x, $y, $shot) {
    Click $x $y -Right; Start-Sleep -Milliseconds 700
    $script:menu = [Menus]::Open()
    "$name menu: $script:menu" | Record
    if ($shot) { Shot $shot }
}
# Click an item of the open menu with the mouse.
function Choose($item) {
    $at = [Menus]::Where($item)
    if ($at) { Click $at[0] $at[1]; Start-Sleep 1 } else { "no $item in the menu" | Record }
}
# Where a window is: left, top, width, height.
function Find-Window($class) {
    if ([Native]::Windows() -match "(?m)^$([regex]::Escape($class)) \[.*?\] (-?\d+),(-?\d+) (\d+)x(\d+)") {
        return [int[]] $Matches[1..4]
    }
}
function Use-Settings([string[]] $lines) {
    [IO.File]::WriteAllLines("$env:LOCALAPPDATA\Crate\settings.txt", $lines)
    [Menus]::SettingsChanged(); Start-Sleep 2
}
function Open-Start { Escape; Escape; Escape; Keys 0x5B; Start-Sleep 1; Find-Window "Crate.Launcher" }
function End-Apps { Get-Process SystemSettings, ApplicationFrameHost, wsl, WindowsTerminal, notepad, cmd, charmap, Taskmgr, crate-settings, crate-files -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep 2 }

End-Apps; EndPrompts; Escape

Section "taskbar menus"
Start-Process charmap; Start-Process cmd; Start-Sleep 3
[Native]::Windows() | Record
Check "the bar is above every window" ([Native]::Windows() -match "^(Crate.\w+ .*\n)*Crate.Bar")
Menu "empty bar" ($W / 2 + 60) $bar "80-bar-menu"
Check "empty bar menu has Task Manager and settings" ($menu -match "Task Manager" -and $menu -match "Taskbar settings"); Escape
Menu "clock" ($W - 44) $bar "81-clock-menu"
Check "clock menu has Crate settings" ($menu -match "Crate settings"); Escape
Menu "Start button" 24 $bar "82-start-button-menu"; Escape
$ended = $false
foreach ($i in 0..8) {
    Menu "button $i" (72 + 48 * $i) $bar
    if ($menu -match "Character Map" -and $menu -match "End task") {
        Shot "83-app-menu"
        Check "app menu has pin, end task and close" ($menu -match "Pin to taskbar" -and $menu -match "Close window")
        Enter-Text "e"; Start-Sleep 2
        $ended = -not (Get-Process charmap -ErrorAction SilentlyContinue)
        break
    }
    Escape
}
Check "End task ends the program" $ended
[Native]::SetCursorPos($W - 104, $bar) | Out-Null; Start-Sleep 2; Shot "84-tip"
Drag 72 $bar 172 $bar "85-dragging-a-button"
Drag 168 $bar 72 $bar

Section "Store apps"
Menu "Start button" 24 $bar; Choose "Windows settings"; Start-Sleep 8; Shot "90-windows-settings"
Get-Process ShellAppRuntime, SystemSettings, ApplicationFrameHost, CalculatorApp -ErrorAction SilentlyContinue | ForEach-Object { "running: $($_.Name)" } | Record
Check "Windows settings opens without Explorer" ([Native]::Windows() -match "(?m)^ApplicationFrameWindow ")
End-Apps
Start-Process "shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App" -ErrorAction SilentlyContinue; Start-Sleep 8; Shot "90-calculator"
Check "Calculator opens without Explorer" ([Native]::Windows() -match "(?m)^ApplicationFrameWindow ")
Get-Process CalculatorApp -ErrorAction SilentlyContinue | Stop-Process -Force
End-Apps; Escape
Start-Process charmap; Start-Sleep 2

Section "tray programs"
$log = "$Out\tray.txt"
$helper = Start-Process powershell -PassThru -WindowStyle Hidden -ArgumentList "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", "`"$PSScriptRoot\harness-tray.ps1`"", "-Log", "`"$log`""
foreach ($try in 1..20) { if (Test-Path $log) { break }; Start-Sleep 1 }
Start-Sleep 2
$first = $W - 212; $second = $W - 180
[Native]::SetCursorPos($first, $bar) | Out-Null; Start-Sleep 2; Shot "86-tray-tip"
Menu "tray program" $first $bar "87-tray-menu"
Check "right-click opens the program's own menu" ($menu -eq "Show | Open | Close")
Enter-Text "o"; Start-Sleep 1
Check "choosing Open reaches the program" ((Get-Content $log) -contains "menu item: Open")
Menu "tray program again" $first $bar; Click 500 200; Start-Sleep 1
Check "clicking elsewhere closes the menu" ([Menus]::Open() -eq "")
Click $second $bar; Start-Sleep 2; Shot "88-tray-window"
Check "left-click opens the hub window" ([Native]::Windows() -match "\[Hub\]")
Drag $second $bar ($first - 10) $bar "89-dragging-a-tray-icon"
Check "the hidden icons panel closes after a drag" ($null -eq (Find-Window "Crate.Flyout"))
Get-Content $log | ForEach-Object { "tray program: $_" } | Record
Stop-Process -Id $helper.Id -Force; Start-Sleep 1

Section "settings window"
End-Apps
Click ($W - 44) $bar -Right; Start-Sleep 1; Enter-Text "c"; Start-Sleep 2
$at = Find-Window "Crate.Settings"
Check "the clock menu opens the settings" ($null -ne $at); Shot "91-settings"
End-Apps
foreach ($page in "desktop", "taskbar", "start", "files", "file-actions", "system") {
    Start-Process "$Bin\crate-settings.exe" -ArgumentList $page; Start-Sleep 1
    Shot "92-settings-$page"
}
End-Apps

Section "Start: folders, names and power"
$s = Open-Start
"Start is at $s" | Record
function Tile($i) { ($s[0] + 66 + 109 * $i), ($s[1] + 150) }
Shot "93-start"
$a = Tile 1; $b = Tile 2
Drag $a[0] $a[1] ($b[0] + 32) $b[1] "94-dragging-between"
$s = Open-Start
Drag $a[0] $a[1] $b[0] $b[1] "95-dragging-onto"
Shot "96-naming-a-folder"
Enter-Text "Tools"; Keys 0x0D; Start-Sleep 1; Shot "97-folder"
$pins = Get-Content "$env:LOCALAPPDATA\Crate\start-pins*" -ErrorAction SilentlyContinue
$pins | ForEach-Object { "pin: $_" } | Record
Check "a folder called Tools was saved" ($pins -match "Tools")
$s = Open-Start; Shot "98-start-with-folder"
Click ($s[0] + 648) ($s[1] + $s[3] - 28); Start-Sleep 1; Shot "99-power-menu"
"power menu: $([Menus]::Open())" | Record
Check "the power menu has sign out, shut down and restart" ([Menus]::Open() -match "Sign out.*Shut down.*Restart")
Escape
$s = Open-Start; Click ($s[0] + 60) ($s[1] + $s[3] - 28); Start-Sleep 1
"account menu: $([Menus]::Open())" | Record; Escape; Escape
$s = Open-Start; Enter-Text "system32"; Start-Sleep 1; Shot "100-folder-search"; Escape; Escape

Section "positions"
Start-Process notepad; Start-Sleep 2
foreach ($edge in "top", "left", "right") {
    Use-Settings "bar-edge=$edge", "bar-icons=centre", "accent=blue", "start-across=start", "start-down=start"
    "bar on the ${edge}: $(Find-Window 'Crate.Taskbar') / $(Find-Window 'Crate.Bar') / $(Find-Window 'Shell_TrayWnd')" | Record
    "Start: $(Open-Start)" | Record
    Shot "101-bar-$edge"; Escape
    $x, $y = switch ($edge) { "top" { ($W - 44), 24 } "left" { 36, ($H - 26) } "right" { ($W - 36), ($H - 26) } }
    Menu "clock, bar on the $edge" $x $y "104-menu-$edge"
    Check "clock menu with the bar on the $edge" ($menu -match "Crate settings"); Escape
}
Use-Settings "look=light", "bar-icons=end", "bar-size=large", "start-across=end", "start-down=end", "start-names=off"
"Start: $(Open-Start)" | Record; Shot "102-light"; Escape
Use-Settings "bar-icons=centre", "bar-size=small"
"Start: $(Open-Start)" | Record; Shot "103-centred"; Escape
Remove-Item "$env:LOCALAPPDATA\Crate\settings.txt"; [Menus]::SettingsChanged(); Start-Sleep 2
End-Apps
