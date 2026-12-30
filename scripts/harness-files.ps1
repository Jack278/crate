# The file manager, for harness.ps1, which loads this file after
# harness-features.ps1 while Crate is the shell.

$test = "$env:TEMP\crate-files-test"
Remove-Item $test -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory "$test\Inner", "$test\Many" | Out-Null
"alpha" | Set-Content "$test\a.txt"; "beta" | Set-Content "$test\b.txt"; "# Title" | Set-Content "$test\notes.md"
1..10000 | ForEach-Object { [IO.File]::WriteAllText("$test\Many\file $_.txt", "x") }

function Files-Titles { [regex]::Matches([Native]::Windows(), "(?m)^Crate.Files \[(.*?)\]") | ForEach-Object { $_.Groups[1].Value } }
function Open-Files([string[]] $arguments) {
    if ($arguments) { Start-Process "$Bin\crate-files.exe" -ArgumentList $arguments } else { Start-Process "$Bin\crate-files.exe" }
    Start-Sleep 2
    $script:f = Find-Window "Crate.Files"
}
# A row of the details view, counted from 0, and anything else in the window.
function Row($i) { ($f[0] + 330), ($f[1] + 176 + 34 * $i) }
function Click-Row($i, [switch] $Right) { $x, $y = Row $i; Click $x $y -Right:$Right; Start-Sleep -Milliseconds 400 }

Section "file manager: opening"
End-Apps; EndPrompts; [Native]::MinimiseAll()
Keys 0x5B, 0x45; Start-Sleep 3
Check "Win+E opens the file manager" (@(Files-Titles).Count -eq 1); Shot "110-files-home"
Open-Files "`"$test`""
"window at $f, titles: $(Files-Titles)" | Record
Check "a folder opens as a tab of the same window" (@(Files-Titles).Count -eq 1 -and "$(Files-Titles)" -match "crate-files-test"); Shot "111-files-folder"

Section "file manager: menus and names"
# Folders come first: Inner, Many, a.txt, b.txt, notes.md.
Click-Row 2 -Right; Start-Sleep -Milliseconds 500
"file menu: $([Menus]::Open())" | Record; Shot "112-file-menu"
Check "the file menu has the usual commands" ([Menus]::Open() -match "Cut \| Copy \| Rename \| Delete.*Open.*Open with.*Properties")
Escape; Escape
Click-Row 3; Keys 0x71; Enter-Text "c"; Keys 0x0D; Start-Sleep 1
Check "F2 renames and keeps the ending" ((Test-Path "$test\c.txt") -and -not (Test-Path "$test\b.txt"))
Keys 0x11, 0x5A; Start-Sleep 1
Check "Ctrl+Z takes the rename back" (Test-Path "$test\b.txt")
Click-Row 3; Keys 0x2E; Start-Sleep 2
Check "Delete removes a file" (-not (Test-Path "$test\b.txt"))
Keys 0x11, 0x5A; Start-Sleep 2
Check "Ctrl+Z brings it back from the Recycle Bin" (Test-Path "$test\b.txt")

Click-Row 3 -Right; Start-Sleep -Milliseconds 500; Choose "Delete"; Start-Sleep 1
Check "clicking Delete in the menu removes a file" (-not (Test-Path "$test\b.txt"))
Keys 0x11, 0x5A; Start-Sleep 2

Section "file manager: copying and dragging"
Click-Row 2; Keys 0x11, 0x43; Keys 0x11, 0x56; Start-Sleep 2
$copies = @(Get-ChildItem $test -File -Filter "a*").Count
Check "Ctrl+C and Ctrl+V copy a file" ($copies -eq 2)
Keys 0x11, 0x5A; Start-Sleep 2
$x1, $y1 = Row 2; $x2, $y2 = Row 0
Drag $x1 $y1 $x2 $y2 "113-dragging-a-file"; Start-Sleep 1
Check "dragging a file onto a folder moves it" ((Test-Path "$test\Inner\a.txt") -and -not (Test-Path "$test\a.txt")); Shot "114-files-dropped"
Drag ($f[0] + 60) ($f[1] + 22) ($f[0] + 400) ($f[1] + 420) "115-dragging-a-tab"
Check "a tab becomes a window of its own" (@(Files-Titles).Count -eq 2)
"titles: $((Files-Titles) -join ', ')" | Record; Shot "116-two-windows"
# The new window hangs from the mouse by its tab, so that is where the tab is.
Drag ($f[0] + 400) ($f[1] + 420) ($f[0] + 300) ($f[1] + 22) "121-dragging-a-tab-back"
Check "dropping it on the tabs of the other window joins them again" (@(Files-Titles).Count -eq 1); Shot "122-joined"

Section "file manager: other programs"
End-Apps
Start-Process explorer.exe "C:\Windows\Web"; Start-Sleep 6
"windows, front to back:" | Record
[Native]::Windows() | Record
Check "a folder opened in Explorer appears in Crate" ("$(Files-Titles)" -match "Web" -and $null -eq (Find-Window "CabinetWClass")); Shot "117-taken-over"
End-Apps
Start-Process explorer.exe "/select,C:\Windows\System32\drivers\etc\hosts"; Start-Sleep 6
Check "a file shown in Explorer appears in Crate" ("$(Files-Titles)" -match "etc" -and $null -eq (Find-Window "CabinetWClass")); Shot "118-selected-file"

Section "desktop: pasting files"
End-Apps; [Native]::MinimiseAll()
Set-Clipboard -Path "$test\b.txt"
Click 600 400; Start-Sleep -Milliseconds 500; Keys 0x11, 0x56; Start-Sleep 3; Shot "120-desktop-paste"
Check "Ctrl+V puts a file on the desktop" (Test-Path "$([Environment]::GetFolderPath('Desktop'))\b.txt")

Click 600 400 -Right; Start-Sleep 1; Shot "123-desktop-menu"
"desktop menu: $([Menus]::Open())" | Record
Check "the desktop menu opens" ([Menus]::Open() -match "Paste"); Escape; Escape
Click 53 140 -Right; Start-Sleep 1; Shot "124-desktop-file-menu"
"desktop file menu: $([Menus]::Open())" | Record
Check "the menu of a file on the desktop opens" ([Menus]::Open() -match "Cut \| Copy \| Rename \| Delete.*Properties"); Escape; Escape

Section "file manager: network"
End-Apps
# This machine is thrown away, so it can share a folder and answer to others.
New-SmbShare -Name CrateShare -Path "$test\Inner" -FullAccess Everyone -ErrorAction SilentlyContinue | Out-Null
Set-NetConnectionProfile -NetworkCategory Private -ErrorAction SilentlyContinue
Set-NetFirewallRule -Group "@FirewallAPI.dll,-32752" -Enabled True -Profile Any -ErrorAction SilentlyContinue
"fdPHost", "FDResPub", "SSDPSRV", "upnphost" | ForEach-Object { Start-Service $_ -ErrorAction SilentlyContinue }
function Last-Items { [int] ([regex]::Matches((Get-Content "$logs\files.log" -Raw), "trace folder items=(\d+)") | Select-Object -Last 1).Groups[1].Value }
Open-Files "\\localhost"; Start-Sleep 3; Shot "125-shares"
Check "the shares of a computer are listed" ("$(Files-Titles)" -match "localhost" -and (Last-Items) -ge 1)
Click ($f[0] + 330) ($f[1] + 176); Keys 0x0D; Start-Sleep 3; Shot "126-share"
Check "a share opens" ("$(Files-Titles)" -match "CrateShare")
$before = @(Select-String "trace folder" "$logs\files.log").Count
Open-Files "network"; Start-Sleep 25; Shot "127-network"
# An empty page writes no line of its own.
$found = if (@(Select-String "trace folder" "$logs\files.log").Count -gt $before) { Last-Items } else { 0 }
$known = @((New-Object -ComObject Shell.Application).Namespace(18).Items() | ForEach-Object { $_.Path })
"in Windows' own list: $($known -join ', ')" | Record
Get-Service fdPHost, FDResPub, SSDPSRV, upnphost | ForEach-Object { "$($_.Name) $($_.Status)" } | Record
"network is $((Get-NetConnectionProfile).NetworkCategory)" | Record
$computers = @($known | Where-Object { $_ -match "^\\\\[^\\]+$" }).Count
Check "Crate lists the computers that Windows lists: $found of $computers" ($found -ge $computers)
Remove-SmbShare -Name CrateShare -Force -ErrorAction SilentlyContinue

Section "file manager: sound"
End-Apps
$sound = "$test\ring.wav"
Copy-Item "$env:windir\Media\Alarm01.wav" $sound
function In-Use { try { [IO.File]::Open($sound, "Open", "ReadWrite", "None").Close(); $false } catch { $true } }
Open-Files "--select", "`"$sound`""
$before = In-Use
Keys 0x20; Start-Sleep 1; Keys 0x0D; Start-Sleep 2; Shot "128-sound"
Check "Space and Enter open a sound" (-not $before -and (In-Use))
Keys 0x20; Start-Sleep 1
Check "closing the preview lets go of the file" (-not (In-Use))

Section "file manager: speed"
End-Apps
Remove-Item "$logs\files.log" -ErrorAction SilentlyContinue
foreach ($try in 1..3) {
    $watch = [Diagnostics.Stopwatch]::StartNew()
    Start-Process "$Bin\crate-files.exe" "`"$test\Many`""
    while (-not (Find-Window "Crate.Files") -and $watch.Elapsed.TotalSeconds -lt 10) { Start-Sleep -Milliseconds 5 }
    "window after $($watch.ElapsedMilliseconds) ms" | Record
    Start-Sleep 2
    if ($try -eq 1) { Shot "119-many-files" }
    Get-Process crate-files | ForEach-Object { "memory $([math]::Round($_.PrivateMemorySize64 / 1MB, 1)) MB" } | Record
    Get-Process crate-files | Stop-Process -Force; Start-Sleep 1
}
$times = Get-Content "$logs\files.log" | Select-String "trace folder items=10000 ms=([\d.]+)" | ForEach-Object { [double] $_.Matches[0].Groups[1].Value }
"10,000 files on the screen after (ms): $($times -join ', ')" | Record
Check "10,000 files appear in under 100 ms" (@($times).Count -eq 3 -and ($times | Measure-Object -Maximum).Maximum -lt 100)
End-Apps
Remove-Item $test -Recurse -Force -ErrorAction SilentlyContinue
