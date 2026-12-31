; Wraps the finished programs in one installer. The work itself is done by
; crate-setup.exe, which also lists Crate under Installed apps.
;
;   ISCC.exe /DVersion=1.0.0 /DArch=x64 /DBin=C:\full\path\to\programs installer\crate.iss
;
; Arch is x64 or x86. The result goes to the folder dist.

#if !Defined(Version) || !Defined(Arch) || !Defined(Bin)
  #error Pass /DVersion, /DArch and /DBin
#endif

[Setup]
AppId=Crate
AppName=Crate
AppVersion={#Version}
AppPublisherURL=https://github.com/Jack278/Crate
VersionInfoVersion={#Version}
; Windows 11
MinVersion=10.0.22000
ArchitecturesAllowed={#Arch}compatible
; Crate is installed per user, and crate-setup refuses administrator rights.
PrivilegesRequired=lowest
CreateAppDir=no
Uninstallable=no
DisableProgramGroupPage=yes
LicenseFile=..\LICENSE
InfoBeforeFile=warning.txt
SetupIconFile=..\images\icons\setup.ico
WizardStyle=modern
OutputDir=..\dist
OutputBaseFilename=Crate-{#Version}-windows11-{#Arch}-setup

[Messages]
FinishedLabelNoIcons=Crate is installed. Sign out and back in to start using it.%n%nTo get Explorer back at any time, press Ctrl+Alt+Shift+E.

[Files]
Source: "{#Bin}\crate-*.exe"; Flags: dontcopy

[Code]
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Code: Integer;
  Output: TExecOutput;
begin
  Result := '';
  if CheckForMutexes('Local\Crate.ShellCore') then
  begin
    Result := 'Crate is running. Press Ctrl+Alt+Shift+E to close it, then try again.';
    Exit;
  end;
  { Setup matches whole destination paths, so the pattern needs the folder. }
  ExtractTemporaryFiles('{tmp}\crate-*.exe');
  { The page with the warning stands in for the check that --allow-physical skips. }
  if not ExecAndCaptureOutput(ExpandConstant('{tmp}\crate-setup.exe'),
    'install --allow-physical', '', SW_HIDE, ewWaitUntilTerminated, Code, Output) then
    Result := 'Crate was not installed: ' + SysErrorMessage(Code)
  else if Code <> 0 then
    Result := 'Crate was not installed.' + #13#10 + StringJoin(#13#10, Output.StdErr);
end;
