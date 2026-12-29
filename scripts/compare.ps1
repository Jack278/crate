# Times Crate against Windows Explorer on this computer.
#
# It covers the screen with a plain window, asks one of the two for something,
# and photographs the screen until the picture stops changing. The time is from
# the request to the first photograph that looks like the last one, so it
# includes the animations of Windows. Both are measured the same way.
#
# Leave the mouse and keyboard alone while it runs. It never ends Explorer.
#
#   .\scripts\compare.ps1 -Bin target\release

param(
    [string] $Bin = "$PSScriptRoot\..\target\release",
    [int] $Rounds = 7,
    [ValidateSet("few", "many", "icons", "another", "enter", "menu", "start")]
    [string[]] $Only = @("few", "many", "icons", "another", "enter", "menu", "start"),
    # Save the last photograph of every kind here.
    [string] $Pictures
)

$ErrorActionPreference = "Stop"
$Bin = (Resolve-Path $Bin).Path
if (Get-Process crate-* -ErrorAction SilentlyContinue) { throw "Close Crate first." }
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type -ReferencedAssemblies System.Windows.Forms, System.Drawing @"
using System; using System.Collections.Generic; using System.Diagnostics; using System.Drawing;
using System.Runtime.InteropServices; using System.Text; using System.Windows.Forms;
public static class Watch {
  delegate bool Each(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(Each e, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr p, Each e, IntPtr l);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassNameW(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern uint RegisterWindowMessageW(string s);
  [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] static extern bool AllowSetForegroundWindow(int pid);
  [DllImport("user32.dll")] static extern IntPtr GetDC(IntPtr h);
  [DllImport("user32.dll")] static extern int ReleaseDC(IntPtr h, IntPtr dc);
  [DllImport("gdi32.dll")] static extern int SetStretchBltMode(IntPtr dc, int m);
  [DllImport("gdi32.dll")] static extern bool StretchBlt(IntPtr d, int x, int y, int w, int h, IntPtr s, int sx, int sy, int sw, int sh, uint op);
  const int Step = 4;
  // So few different points are a blinking cursor at most. An icon has more.
  const int Few = 12;
  public static double PhotographMs;
  public static Bitmap Last;
  static List<Form> covers = new List<Form>();
  public static void Cover() {
    foreach (Screen s in Screen.AllScreens) {
      var f = new Form { FormBorderStyle = FormBorderStyle.None, StartPosition = FormStartPosition.Manual, Bounds = s.Bounds, BackColor = Color.FromArgb(60, 60, 60), ShowInTaskbar = false };
      f.Show(); covers.Add(f);
    }
    Front();
  }
  public static void Front() { // On top of everything for a moment, then only in front of ordinary windows.
    foreach (var f in covers) { f.TopMost = true; f.TopMost = false; }
    covers[0].Activate(); AllowSetForegroundWindow(-1); Application.DoEvents(); }
  public static void Uncover() { foreach (var f in covers) f.Close(); }
  public static List<IntPtr> Windows(string cls) {
    var found = new List<IntPtr>();
    EnumWindows((h, l) => { if (IsWindowVisible(h) && Class(h) == cls) found.Add(h); return true; }, IntPtr.Zero);
    return found;
  }
  static string Class(IntPtr h) { var s = new StringBuilder(200); GetClassNameW(h, s, 200); return s.ToString(); }
  public static IntPtr Child(IntPtr parent, string cls) {
    IntPtr found = IntPtr.Zero;
    EnumChildWindows(parent, (h, l) => { if (IsWindowVisible(h) && Class(h) == cls) { found = h; return false; } return true; }, IntPtr.Zero);
    return found;
  }
  public static void Broadcast(string message) { PostMessageW(new IntPtr(0xffff), RegisterWindowMessageW(message), IntPtr.Zero, IntPtr.Zero); }
  // Every fourth pixel in both directions.
  static int[] Photograph(Bitmap into, Rectangle of) {
    using (var g = Graphics.FromImage(into)) {
      IntPtr d = g.GetHdc(), s = GetDC(IntPtr.Zero);
      SetStretchBltMode(d, 3);
      StretchBlt(d, 0, 0, into.Width, into.Height, s, of.X, of.Y, of.Width, of.Height, 0x00CC0020);
      ReleaseDC(IntPtr.Zero, s); g.ReleaseHdc(d);
    }
    var data = into.LockBits(new Rectangle(0, 0, into.Width, into.Height), System.Drawing.Imaging.ImageLockMode.ReadOnly, System.Drawing.Imaging.PixelFormat.Format32bppRgb);
    var pixels = new int[into.Width * into.Height];
    Marshal.Copy(data.Scan0, pixels, 0, pixels.Length); into.UnlockBits(data);
    return pixels;
  }
  static int Differ(int[] a, int[] b) {
    int n = 0;
    for (int i = 0; i < a.Length; i++) if (a[i] != b[i]) {
      int x = a[i], y = b[i];
      if (Math.Abs((x & 255) - (y & 255)) > 24 || Math.Abs((x >> 8 & 255) - (y >> 8 & 255)) > 24 || Math.Abs((x >> 16 & 255) - (y >> 16 & 255)) > 24) n++;
    }
    return n;
  }
  // The part of the main screen in which something changed, a little larger.
  static Rectangle Changed(int[] a, int[] b, int width, Rectangle of) {
    int l = int.MaxValue, t = int.MaxValue, r = -1, u = -1;
    for (int i = 0; i < a.Length; i++) if (a[i] != b[i]) {
      int x = i % width, y = i / width;
      l = Math.Min(l, x); r = Math.Max(r, x); t = Math.Min(t, y); u = Math.Max(u, y);
    }
    if (r < 0) return of;
    var found = Rectangle.FromLTRB(of.X + l * Step - 40, of.Y + t * Step - 40, of.X + r * Step + 40, of.Y + u * Step + 40);
    return Rectangle.Intersect(found, of);
  }
  // The main screen without the taskbar.
  public static Rectangle Everything { get { return Screen.PrimaryScreen.WorkingArea; } }
  public static Rectangle LastChanged;
  // Milliseconds until the picture is finished, or -1 if nothing happened.
  public static double Time(Rectangle of, Action act) {
    var into = new Bitmap(of.Width / Step, of.Height / Step, System.Drawing.Imaging.PixelFormat.Format32bppRgb);
    var frames = new List<int[]>(); var at = new List<double>();
    int[] before = Photograph(into, of);
    var clock = Stopwatch.StartNew();
    act();
    double changed = -1; int[] previous = before;
    while (clock.ElapsedMilliseconds < 8000) {
      var frame = Photograph(into, of);
      // Afterwards, so that the time is never better than the truth.
      double now = clock.Elapsed.TotalMilliseconds;
      frames.Add(frame); at.Add(now);
      if (Differ(previous, frame) > Few) changed = now;
      previous = frame;
      if (changed >= 0 && now - changed > 700) break;
    }
    PhotographMs = at.Count > 1 ? (at[at.Count - 1] - at[0]) / (at.Count - 1) : 0;
    Last = into;
    var last = frames[frames.Count - 1];
    LastChanged = Changed(before, last, into.Width, of);
    int total = Differ(before, last);
    if (total < 400) return -1;
    int first = frames.Count - 1;
    while (first > 0 && Differ(frames[first - 1], last) <= Few) first--;
    return at[first];
  }
}
"@
[Watch]::SetProcessDPIAware() | Out-Null

$root = Join-Path ([IO.Path]::GetTempPath()) "crate-compare"
Remove-Item $root -Recurse -Force -ErrorAction SilentlyContinue
$few = "$root\few"; $many = "$root\outer\many"; $programs = "$root\programs"
New-Item -ItemType Directory $few, $many, $programs, "$root\data" | Out-Null
1..30 | ForEach-Object { [IO.File]::WriteAllText("$few\file $_.txt", "x") }
1..10000 | ForEach-Object { [IO.File]::WriteAllText("$many\file $_.txt", "x") }
Get-ChildItem "$env:windir\System32\*.exe" | Where-Object { $_.Length -gt 100KB -and $_.Length -lt 2MB } | Select-Object -First 40 | Copy-Item -Destination $programs
# Crate keeps its settings here, so your own stay as they are.
$usual = $env:LOCALAPPDATA

$shell = New-Object -ComObject Shell.Application
$script:mine = $null
function Wait-Window($class, $known) {
    foreach ($i in 1..200) {
        $new = [Watch]::Windows($class) | Where-Object { $_ -notin $known } | Select-Object -First 1
        if ($new) { return $new }
        Start-Sleep -Milliseconds 25
    }
    throw "no $class window"
}
function Open-Explorer($arguments) {
    $known = [Watch]::Windows("CabinetWClass")
    Start-Process explorer.exe $arguments
    $script:mine = Wait-Window "CabinetWClass" $known; Start-Sleep -Milliseconds 1200
}
function Close-Explorer($known) {
    [Watch]::Windows("CabinetWClass") | Where-Object { $_ -notin $known } | ForEach-Object { [Watch]::PostMessageW($_, 0x10, 0, 0) | Out-Null }
    Start-Sleep -Milliseconds 700
}
function Start-Crate($program, $arguments) {
    $env:LOCALAPPDATA = "$root\data"
    try { Start-Process "$Bin\$program.exe" $arguments } finally { $env:LOCALAPPDATA = $usual }
}
function Open-Files($arguments) { Start-Crate "crate-files" $arguments; $script:mine = Wait-Window "Crate.Files" @(); Start-Sleep -Milliseconds 1200 }
function End-Crate { Get-Process crate-files, crate-launcher -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 500 }
function Post($window, $message, $w, $l) { [Watch]::PostMessageW($window, $message, [IntPtr] $w, [IntPtr] $l) | Out-Null }

# For each: what to do first, and what to time.
$kinds = [ordered] @{
    few     = @("Open a folder with 30 files, no window open yet",
                { }, { Start-Process explorer.exe "`"$few`"" },
                { }, { Start-Crate "crate-files" "`"$few`"" })
    many    = @("Open a folder with 10,000 files, no window open yet",
                { }, { Start-Process explorer.exe "`"$many`"" },
                { }, { Start-Crate "crate-files" "`"$many`"" })
    icons   = @("Open a folder with 40 programs that have their own icons",
                { }, { Start-Process explorer.exe "`"$programs`"" },
                { }, { Start-Crate "crate-files" "`"$programs`"" })
    another = @("Open another folder while one is open",
                { Open-Explorer "`"$root\outer`"" }, { Start-Process explorer.exe "`"$few`"" },
                { Open-Files "`"$root\outer`"" }, { Start-Crate "crate-files" "`"$few`"" })
    enter   = @("Go into a folder with 10,000 files",
                { Open-Explorer "`"$root\outer`""; $script:page = $shell.Windows() | Where-Object { $_.HWND -eq [int64] $script:mine } | Select-Object -First 1 }, { $script:page.Navigate2($many) },
                { Open-Files @("--select", "`"$many`"") }, { Post $script:mine 0x100 0x0D 0 })
    menu    = @("Open the menu of a file",
                { Open-Explorer "/select,`"$few\file 1.txt`""; $script:view = [Watch]::Child($script:mine, "SHELLDLL_DefView") }, { Post $script:view 0x7B $script:view ([IntPtr] (-1)) },
                { Open-Files @("--select", "`"$few\file 1.txt`"") }, { Post $script:mine 0x100 0x5D 0 })
    start   = @("Open Start",
                { $script:bar = [Watch]::Windows("Shell_TrayWnd")[0] }, { Post $script:bar 0x112 0xF130 0 },
                { }, { [Watch]::Broadcast("Crate.OpenStart") })
}

function Middle($values) { $s = @($values | Sort-Object); $s[[math]::Floor($s.Count / 2)] }
$results = @()
$photograph = 0
[Watch]::Cover()
try {
    foreach ($name in $Only) {
        $what, $before1, $act1, $before2, $act2 = $kinds[$name]
        $times = @{ Explorer = @(); Crate = @() }
        $part = @{ Explorer = [Watch]::Everything; Crate = [Watch]::Everything }
        if ($name -eq "start") { Start-Crate "crate-launcher" "--alongside"; Start-Sleep 4 }
        # Taking turns spreads anything else the computer does over both. The
        # first round only fills the caches, and finds the part of the screen
        # to photograph: a smaller picture can be taken more often.
        foreach ($round in 0..$Rounds) {
            foreach ($side in "Explorer", "Crate") {
                $known = [Watch]::Windows("CabinetWClass")
                [Watch]::Front(); Start-Sleep -Milliseconds 200
                $before, $act = if ($side -eq "Explorer") { $before1, $act1 } else { $before2, $act2 }
                . $before
                $ms = [Watch]::Time($part[$side], [Action] $act)
                if ($round -eq 0) { $part[$side] = [Watch]::LastChanged }
                elseif ($ms -lt 0) { throw "$side did nothing: $what" }
                else { $times[$side] += $ms; $photograph = [math]::Max($photograph, [Watch]::PhotographMs) }
                if ($Pictures -and $round -eq $Rounds) { [Watch]::Last.Save((Join-Path $Pictures "$name-$side.png")) }
                if ($name -eq "start") { & $act; Start-Sleep -Milliseconds 700 }
                elseif ($side -eq "Explorer") { Close-Explorer $known } else { End-Crate }
            }
        }
        $explorer, $crate = (Middle $times.Explorer), (Middle $times.Crate)
        $results += [pscustomobject] @{
            What = $what; Explorer = [math]::Round($explorer); Crate = [math]::Round($crate)
            Times = "{0:0.0}x" -f ($explorer / $crate)
            ExplorerAll = ($times.Explorer | Sort-Object | ForEach-Object { [math]::Round($_) }) -join " "
            CrateAll = ($times.Crate | Sort-Object | ForEach-Object { [math]::Round($_) }) -join " "
        }
        End-Crate
    }
} finally {
    [Watch]::Uncover(); End-Crate
    Remove-Item $root -Recurse -Force -ErrorAction SilentlyContinue
}
$results | Format-List
"at least one photograph every $([math]::Round($photograph)) ms"
