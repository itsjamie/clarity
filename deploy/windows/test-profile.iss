; Runs the same profile migration as Setup against disposable fixtures.
[Setup]
AppName=Clarity migration test
AppVersion=1
CreateAppDir=no
Uninstallable=no
PrivilegesRequired=lowest
OutputBaseFilename=TestProfile

[Code]
#include "profile.iss"

procedure Check(Ok: Boolean; const What: String);
begin
  if not Ok then RaiseException(What);
end;

procedure CurStepChanged(Step: TSetupStep);
var
  Root, A, B, Dest: String;
begin
  if Step <> ssInstall then exit;
  Root := ExpandConstant('{tmp}\test');
  A := Root + '\Packages\ClarityShare.Desktop.Development_1234567890123\LocalCache\Local\Clarity\';
  B := Root + '\Packages\ClarityShare.Desktop_9876543210123\LocalCache\Local\Clarity\';
  Dest := Root + '\Clarity\';
  Check(MigrateProfile(Root) = '', 'Clean install');
  Check(ForceDirectories(A) and ForceDirectories(B), 'Create fixtures');
  Check(SaveStringToFile(A + 'identity.json', 'private', False), 'Old profile');
  Check(SaveStringToFile(A + 'contacts.json', 'contacts', False), 'Old contacts');
  Check(SaveStringToFile(A + 'settings.json', 'settings', False), 'Old settings');
  Check(SaveStringToFile(A + 'identity.lock', 'lock', False), 'Old lock');
  Check(SaveStringToFile(B + 'identity.json', 'different', False), 'Second profile');
  Check(MigrateProfile(Root) <> '', 'Ambiguous profiles must be refused');
  Check(not DirExists(Dest), 'No partial migration');
  Check(DeleteFile(B + 'identity.json'), 'Remove second fixture');
  Check(MigrateProfile(Root) = '', 'First install');
  Check(GetSHA256OfFile(Dest + 'identity.json') = GetSHA256OfFile(A + 'identity.json'), 'Protected identity');
  Check(GetSHA256OfFile(Dest + 'contacts.json') = GetSHA256OfFile(A + 'contacts.json'), 'Contacts');
  Check(GetSHA256OfFile(Dest + 'settings.json') = GetSHA256OfFile(A + 'settings.json'), 'Settings');
  Check(not FileExists(Dest + 'identity.lock'), 'Locks must stay behind');
  Check(SaveStringToFile(Dest + 'identity.json', 'newer', False), 'New identity');
  Check(DeleteFile(Dest + 'settings.json'), 'Remove migrated settings');
  Check(MigrateProfile(Root) = '', 'Reinstall');
  Check(not FileExists(Dest + 'settings.json'), 'Must never merge two profiles');
  Check(GetSHA256OfFile(Dest + 'identity.json') <> GetSHA256OfFile(A + 'identity.json'), 'Must not overwrite an identity');
  Check(DeleteFile(Dest + 'identity.json'), 'Remove current identity');
  Check(MigrateProfile(Root) = '', 'Profile with contacts only');
  Check(not FileExists(Dest + 'identity.json'), 'Must not restore a deleted identity over a native profile');
  Log('Clarity profile checks passed');
end;
