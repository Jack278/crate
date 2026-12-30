# More checks for harness.ps1, which loads this file while Crate is the shell.

$screen = [System.Windows.Forms.SystemInformation]::PrimaryMonitorSize
$W = $screen.Width; $H = $screen.Height; $bar = $H - 24
function Enter-Text($text) { [Native]::Type($text); Start-Sleep -Milliseconds 700 }
function Again($text) { Keys 0x11, 0x41; Enter-Text $text }
function Escape { Keys 0x1B; Start-Sleep -Milliseconds 400 }

Section "index service"
& "$Bin\crate-setup.exe" install-indexer 2>&1 | Record
foreach ($try in 1..40) {
    $status = & "$Bin\crate-probe.exe" index x 2>&1
    if ($status -match "ready=true") { break }
    Start-Sleep 5
}
& "$Bin\crate-probe.exe" index notepad exe 2>&1 | Record
& "$Bin\crate-probe.exe" index re 2>&1 | Record
Get-Process crate-indexer -ErrorAction SilentlyContinue | ForEach-Object {
    "indexer private memory $([math]::Round($_.PrivateMemorySize64 / 1MB, 1)) MB, CPU $($_.CPU) s"
} | Record

Section "launcher"
# This machine opens a WSL update prompt by itself, which takes the focus.
[Native]::Layout() | Record
Start-Process notepad; Start-Sleep 3; Enter-Text "typed into notepad"; Shot "09-typing-control"
function EndPrompts { Get-Process wsl, WindowsTerminal -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep 1 }
EndPrompts
1..5 | ForEach-Object { Keys 0x5B; Start-Sleep 1; if ($_ -eq 1) { Shot "10-start" }; Escape }
EndPrompts
Keys 0x5B; Start-Sleep 1
Enter-Text "note"; Shot "11-search-app"
Again "12*(3+4)"; Shot "12-search-maths"
Again "hosts"; Start-Sleep 1; Shot "13-search-file"
Again "bluetooth"; Shot "14-search-setting"
"front window while typing: $([Native]::Front())" | Record
# Notepad and Terminal are Store packages, so this is the way in without Explorer.
Again "terminal"; Keys 0x0D; Start-Sleep 4; Shot "16-started-terminal"
"after starting Terminal: $([Native]::Front())" | Record
Keys 0x5B; Start-Sleep 1; Enter-Text "sound settings"; Keys 0x0D; Start-Sleep 4; Shot "17-sound-settings"
"after sound settings: $([Native]::Front())" | Record
Get-Process rundll32, control -ErrorAction SilentlyContinue | Stop-Process -Force
EndPrompts
Keys 0x12, 0x20; Start-Sleep 1; Shot "15-alt-space"; Escape; Escape

Section "taskbar"
Start-Process notepad; Start-Process notepad; Start-Process cmd
Start-Sleep 5
Shot "20-apps"
"windows, front to back:" | Record
[Native]::Windows() | Record
[Native]::SetCursorPos(72, $bar) | Out-Null; Start-Sleep 2; Shot "21-preview"
[Native]::SetCursorPos(120, $bar) | Out-Null; Start-Sleep 2; Shot "23-preview-group"
Click 72 $bar -Right; Start-Sleep 1; Shot "22-menu"; Escape

Section "flyouts"
Click ($W - 60) $bar; Start-Sleep 1; Shot "30-notifications"; Escape
Click ($W - 120) $bar; Start-Sleep 1; Shot "31-volume"; Escape
Click ($W - 151) $bar; Start-Sleep 2; Shot "32-wifi"; Escape

Section "tray icon, balloon and toast"
$tray = New-Object System.Windows.Forms.NotifyIcon
$tray.Icon = [System.Drawing.SystemIcons]::Information
$tray.Text = "Harness icon"; $tray.Visible = $true
$tray.ShowBalloonTip(5000, "Balloon title", "Balloon text", "Info")
Start-Sleep 1; Shot "40-balloon"
try {
    [Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
    [Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom, ContentType = WindowsRuntime] | Out-Null
    $xml = New-Object Windows.Data.Xml.Dom.XmlDocument
    $xml.LoadXml("<toast><visual><binding template='ToastGeneric'><text>Toast title</text><text>Toast text</text></binding></visual></toast>")
    $id = "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe"
    [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($id).Show((New-Object Windows.UI.Notifications.ToastNotification $xml))
    "toast sent" | Record
} catch { "toast failed: $_" | Record }
Start-Sleep 7; Shot "41-toast"
Click ($W - 60) $bar; Start-Sleep 1; Shot "42-history"; Escape
$tray.Dispose()

Section "Store apps without Explorer"
Get-AppxPackage | Where-Object { $_.Name -match "Calculator|Notepad|Terminal|Photos|Paint" } | ForEach-Object { $_.PackageFamilyName } | Record
foreach ($target in "ms-settings:", "shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App", "wt.exe") {
    try { Start-Process $target -ErrorAction Stop; "$target started" | Record } catch { "$target failed: $_" | Record }
    Start-Sleep 5
}
Get-Process SystemSettings, CalculatorApp, WindowsTerminal, explorer -ErrorAction SilentlyContinue | ForEach-Object { "running: $($_.Name)" } | Record
"windows, front to back:" | Record
[Native]::Windows() | Record
Shot "50-store"
Get-Process SystemSettings, CalculatorApp, ApplicationFrameHost, wsl, WindowsTerminal, notepad, cmd -ErrorAction SilentlyContinue | Stop-Process -Force

Section "desktop"
[Native]::MinimiseAll()
"hello" | Set-Content "$([Environment]::GetFolderPath('Desktop'))\Harness file.txt"
Start-Sleep 2; Shot "60-desktop"
Click 400 300 -Right; Start-Sleep 2; Shot "61-desktop-menu"; Escape
Click 48 40; Start-Sleep 1; Shot "62-selected"
EndPrompts; [Native]::MinimiseAll(); Start-Sleep 1

# The first icon is the Recycle Bin; the second slot holds a file.
Click 53 140; Start-Sleep -Milliseconds 500; Keys 0x71; Start-Sleep -Milliseconds 500
Enter-Text "Renamed"; Shot "63-renaming"; Keys 0x0D; Start-Sleep 2
Get-ChildItem ([Environment]::GetFolderPath('Desktop')) | ForEach-Object { "on the desktop: $($_.Name)" } | Record
Drag 53 140 800 180 "64-dragging"; Shot "65-dropped"
Drag 700 600 20 20 "66-band"

Section "pictures for the README"
Start-Process notepad; Start-Process wt.exe; Start-Sleep 4; [Native]::MinimiseAll(); Start-Sleep 1
"front to back after minimising everything:" | Record
[Native]::Windows() | Record
Shot "70-minimised"
Keys 0x5B; Start-Sleep 1; Shot "71-start"
Enter-Text "note"; Start-Sleep 1; Shot "72-search"; Escape; Escape
