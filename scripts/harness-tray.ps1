# Two tray icons owned by a program of their own, for harness.ps1. One has a
# menu, like MSI Afterburner. The other opens a window, like Logitech's hub.
param([string] $Log)

Add-Type -AssemblyName System.Windows.Forms, System.Drawing
function Note($text) { Add-Content $Log $text }

$menu = New-Object System.Windows.Forms.ContextMenu
foreach ($name in "Show", "Open", "Close") {
    $item = $menu.MenuItems.Add($name)
    $item.add_Click({ param($from) Note "menu item: $($from.Text)" })
}
$menu.add_Popup({ Note "menu opened" })

$first = New-Object System.Windows.Forms.NotifyIcon
$first.Icon = [System.Drawing.SystemIcons]::Shield
$first.Text = "Afterburner stand-in"
$first.ContextMenu = $menu
$first.add_MouseUp({ param($from, $e) Note "first icon: $($e.Button)" })

$hub = New-Object System.Windows.Forms.Form
$hub.Text = "Hub"; $hub.Width = 320; $hub.Height = 200
$hub.StartPosition = "CenterScreen"
$second = New-Object System.Windows.Forms.NotifyIcon
$second.Icon = [System.Drawing.SystemIcons]::Information
$second.Text = "Hub stand-in"
$second.add_MouseUp({ param($from, $e) Note "second icon: $($e.Button)"; $hub.Show(); $hub.Activate() })

# This program was started hidden, and Windows applies that to its first window.
$hub.Show(); $hub.Hide()

$first.Visible = $true
$second.Visible = $true
Note "ready"
[System.Windows.Forms.Application]::Run()
