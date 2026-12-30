# Builds Crate and makes it your Windows shell from the next sign-in.
#
#   powershell -ExecutionPolicy Bypass -File scripts\install.ps1
#
# Run it from a normal prompt, not as administrator. It uses nothing beyond
# Windows and the build tools listed in the README, and downloads no programs
# apart from Rust's own GNU toolchain if your linker needs it.
#
#   -Uninstall       Go back to your previous shell and remove Crate.
#   -Bin FOLDER      Install programs that are already built. Needs no Rust.
#   -AllowPhysical   Install on a real computer instead of a virtual machine.

param(
    [switch] $Uninstall,
    [string] $Bin,
    [switch] $AllowPhysical
)

$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot
$installed = "$env:LOCALAPPDATA\Programs\Crate"

function Stop-Script([string] $message) {
    Write-Host "error: $message" -ForegroundColor Red
    exit 1
}

function Test-MicrosoftLinker {
    $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
    if (-not (Test-Path $vswhere)) { return $false }
    $found = & $vswhere -products * -requiresAny -property installationPath `
        -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 Microsoft.VisualStudio.Component.VC.Tools.ARM64
    [bool] $found
}

# The folder that holds MinGW's tools. A prompt that was open while winget
# installed them does not have them on its PATH yet, so look there as well.
function Find-MinGW {
    $command = Get-Command dlltool.exe -ErrorAction SilentlyContinue
    if ($command) { return Split-Path $command.Source }
    $packages = "$env:LOCALAPPDATA\Microsoft\WinGet\Packages\BrechtSanders.WinLibs.*\mingw64\bin\dlltool.exe"
    $file = Get-Item $packages -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($file) { $file.DirectoryName }
}

function Build-Crate {
    $cargoBin = "$env:USERPROFILE\.cargo\bin"
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue) -and (Test-Path "$cargoBin\cargo.exe")) {
        $env:PATH = "$cargoBin;$env:PATH"
    }
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
        Stop-Script "Rust is not installed. Get it from https://rustup.rs, then run this again."
    }
    $toolchain = @()
    $compiler = (& rustc -vV) -match "^host:"
    if ("$compiler" -notlike "*-msvc" -or -not (Test-MicrosoftLinker)) {
        $mingw = Find-MinGW
        if (-not $mingw) {
            Stop-Script @"
Rust needs a linker to build Crate, and none was found. Install
Microsoft's C++ build tools:

  winget install --id Microsoft.VisualStudio.2022.BuildTools -e --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"

Then run this script again.
"@
        }
        $env:PATH = "$mingw;$env:PATH"
        $gnu = "stable-x86_64-pc-windows-gnu"
        if (-not ((& rustup toolchain list) -match "^$gnu")) {
            & rustup toolchain install $gnu --profile minimal
            if ($LASTEXITCODE) { Stop-Script "could not install Rust's GNU toolchain" }
        }
        $toolchain = @("+$gnu")
    }
    Write-Host "Building Crate. The first time takes several minutes."
    & cargo @toolchain build --release --locked --manifest-path "$root\Cargo.toml" --target-dir "$root\target"
    if ($LASTEXITCODE) { Stop-Script "the build failed, so nothing was installed" }
}

if ($Uninstall) {
    # The installed copy cannot delete itself, so use another one if possible.
    $setup = "$root\target\release\crate-setup.exe", "$installed\crate-setup.exe" |
        Where-Object { Test-Path $_ } | Select-Object -First 1
    if (-not $setup) { Stop-Script "Crate is not installed" }
    & $setup uninstall
    if ($LASTEXITCODE) { Stop-Script "could not put your previous shell back" }
    Write-Host "Sign out and back in to finish."
    exit 0
}

$user = [Security.Principal.WindowsPrincipal] [Security.Principal.WindowsIdentity]::GetCurrent()
if ($user.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    Stop-Script "run this from a normal prompt, not as administrator"
}
if (Get-Process crate-shell-core -ErrorAction SilentlyContinue) {
    Stop-Script "Crate is running. Press Ctrl+Alt+Shift+E to close it, then run this again."
}

if (-not $Bin) {
    Build-Crate
    $Bin = "$root\target\release"
}
if (-not (Test-Path "$Bin\crate-setup.exe")) { Stop-Script "crate-setup.exe is not in $Bin" }

$options = @()
if ($AllowPhysical) { $options += "--allow-physical" }
& "$Bin\crate-setup.exe" install @options
if ($LASTEXITCODE) { Stop-Script "Crate was not installed" }
Write-Host "Sign out and back in to start using it."
