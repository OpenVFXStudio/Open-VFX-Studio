# Update checks (manual, before a release)

The in-app update runs the old version's uninstaller and the new installer while agent sessions may hold OVS's
files. Unit tests cannot cover that; these scripts install and update real test builds on Windows, in a temp folder
whose path has spaces and Korean. They use their own app identity (`studio.openvfx.updatetest`, "OVS Update Test",
no shortcuts), a temp `OVS_HOME` and user-data folder, never contact GitHub (a local feed serves the update), and
uninstall and delete everything they made at the end. They never touch an installed Open VFX Studio.

1. Build the core, studio and scene runtime as for a release (`pnpm --filter desktop run dist -- --dir` does it), then
   two test installers, each in its own folder (the version must contain `-test.`):

   ```
   node scripts/updater-e2e/build.mjs 0.1.6-test.1 %TEMP%\ovs-e2e\old
   node scripts/updater-e2e/build.mjs 0.1.6-test.2 %TEMP%\ovs-e2e\new
   ```

   For the update from the last release, build the old one in a worktree at that release's commit.

2. Run each scenario (each prints PASS/FAIL lines and exits non-zero on a failure):

   ```
   node scripts/updater-e2e/run.mjs in-app       %TEMP%\ovs-e2e\old\OVS-Update-Test-Setup-0.1.6-test.1.exe %TEMP%\ovs-e2e\new\OVS-Update-Test-Setup-0.1.6-test.2.exe
   node scripts/updater-e2e/run.mjs two-installs <old> <new>
   node scripts/updater-e2e/run.mjs old-app      <old> <new>
   node scripts/updater-e2e/run.mjs early-exit   <old> <new>
   node scripts/updater-e2e/run.mjs heal         <old>
   node scripts/updater-e2e/run.mjs in-app       <old> <new> --apostrophe
   ```

   `in-app` drives the installed app over CDP (port 9361, or `OVS_E2E_CDP_PORT`). `heal` leaves a dialog on screen
   for a few seconds: check it reads "The update did not finish".

What each scenario does is at the top of `run.mjs`. The app installs the update on quit there (the Later path):
after Restart to update the installer reopens OVS through Explorer, which drops `OVS_HOME`, so that OVS would use the
real `~/.ovs` of an OVS you run. As a guard, every run watches `~/.ovs/app.json` and `session.json` and stops (and fails)
on any change, putting back a change that names its own folder or core.

## Left-over test installs

A run uninstalls what it installed on every way out (the end, Ctrl+C, the guard). `--keep` leaves the installs and
their folder (`%TEMP%\ovs-updater-e2e\<scenario>-<time>`) installed and registered as "OVS Update Test", for a look;
so can a crash or a killed terminal. Remove a leftover with its own uninstaller and the run's temp home, never
without it:

```
set OVS_HOME=%TEMP%\ovs-updater-e2e\<run>\ovs home
"%TEMP%\ovs-updater-e2e\<run>\설치 폴더\OVS Update Test\Uninstall Open VFX Studio.exe" /S
```

Test builds from `build.mjs` remove nothing from any OVS home on uninstall (`test-include.mjs`), but an install from
an older test build may still clear `<OVS_HOME or ~/.ovs>\runtime`, `engine`, `agents` and `tmp`: set `OVS_HOME`
first. Then delete the run's folder, `%APPDATA%\ovs-update-test` and `%LOCALAPPDATA%\ovs-update-test-updater`.
