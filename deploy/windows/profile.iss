// Windows virtualized the old MSIX profile. Copy only the three persistent
// files, without opening the protected identity or importing a runtime.
// A native profile always wins as a unit, even when it has no identity.
function MigrateProfile(const LocalData: String): String;
var
  Names, Staged, Hashes: array[0..2] of String;
  Packages, Family, Source, Candidate, Dest, Path, Temp: String;
  Entry: TFindRec;
  I, Last: Integer;
begin
  Result := '';
  Names[0] := 'settings.json';
  Names[1] := 'contacts.json';
  Names[2] := 'identity.json';
  Dest := LocalData + '\Clarity\';
  for I := 0 to 2 do
    if FileExists(Dest + Names[I]) then exit;

  Packages := LocalData + '\Packages\';
  Source := '';
  if FindFirst(Packages + 'ClarityShare.Desktop*_*', Entry) then
  try
    repeat
      // The package publisher ID is 13 characters.
      Family := Copy(Entry.Name, 1, Length(Entry.Name) - 13);
      if ((Family = 'ClarityShare.Desktop_') or (Family = 'ClarityShare.Desktop.Development_'))
        and ((Entry.Attributes and $400) = 0) then
      begin
        Candidate := Packages + Entry.Name + '\LocalCache\Local\Clarity\';
        if FileExists(Candidate + 'identity.json') then
        begin
          if Source <> '' then
          begin
            Result := 'More than one packaged Clarity profile was found. Copy the profile you want to ' + Dest + ' and retry.';
            exit;
          end;
          Source := Candidate;
        end;
      end;
    until not FindNext(Entry);
  finally
    FindClose(Entry);
  end;
  if Source = '' then exit;

  Result := 'Could not copy your Clarity profile safely. Quit the old app from the tray and retry. Keep the old app installed until your profile is visible.';
  if not ForceDirectories(Dest) then exit;
  Last := -1;
  try
    for I := 0 to 2 do
    begin
      Path := Source + Names[I];
      if FileExists(Path) then
      begin
        Temp := Dest + 'migrate-' + IntToStr(Random(1000000000)) + '.tmp';
        if not CopyFile(Path, Temp, True) then exit;
        Staged[I] := Temp;
        Hashes[I] := GetSHA256OfFile(Staged[I]);
        if Hashes[I] <> GetSHA256OfFile(Path) then exit;
      end;
    end;
    if Staged[2] = '' then exit;
    for I := 0 to 2 do
      if Staged[I] <> '' then
      begin
        // RenameFile does not replace an existing file. Install identity last.
        if not RenameFile(Staged[I], Dest + Names[I]) then exit;
        Last := I;
      end;
    Result := '';
  finally
    for I := 0 to 2 do
      if Staged[I] <> '' then
      begin
        if I > Last then DeleteFile(Staged[I])
        else if (Result <> '') and FileExists(Dest + Names[I])
          and (GetSHA256OfFile(Dest + Names[I]) = Hashes[I]) then
          DeleteFile(Dest + Names[I]);
      end;
  end;
end;
