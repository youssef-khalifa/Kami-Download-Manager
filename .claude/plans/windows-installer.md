# Deployment: windows-installer

**Flow:** deployment
**Started:** 2026-12-04
**What ships:** Sluice 0.1.0 as a Windows installer (`.exe`). It covers the transfer engine (`8eb1186`) and media capture (`90f81f7`) on branch `transfer-engine`.
**Asked by the owner (2026-12-04):** "after u finish commit and build me the app as a installable .exe file and i want to outscource this app". The commit is done. This flow builds the installer. Open-source preparation comes after it.

## Step 1 — Pre-Deploy Clarification (@planner)

The owner's standing delegation answers the scoping questions: "just dont ask me for anything else just do whatever is best". Below, each question is answered from the record or from the code, and each choice says why. Publishing, pushing, signing with a bought certificate and the licence are outward-facing, so they are not part of this flow; they are asked at the end.

| Question | Answer | Source |
| --- | --- | --- |
| Which environment? | The owner's Windows PC (Windows 10 Pro 19045, x64), installed for the current user. The same installer can go to other users once the repository is published | The owner's request; `bundle.windows.nsis.installMode` is already `currentUser` |
| What changed? | The first installer. Until now Sluice ran from `target\release`, with the browser host registered by `scripts\register-dev-host.ps1` | README, "Install, step by step" |
| Migration scripts? | SQLite migrations 1 to 3 run inside the app at its first start (`store/migrate.rs`). This machine has no `%LOCALAPPDATA%\Sluice` yet, so the first start creates a new database at version 3 | Checked: the folder is absent |
| Breaking changes? | None for a user. The installer carries the extension built from the same commit, so the extension and the host match. The dev host registration, if anyone has one, is replaced by the installed one: same host name and extension id | `extension/manifest.json` key; host name `local.sluice.host` |

### State before this flow (checked 2026-12-04, read-only)

Every one of these is absent: the native host keys of Chrome, Edge and Firefox (`HKCU\Software\...\NativeMessagingHosts\local.sluice.host`), the uninstall key `HKCU\...\Uninstall\Sluice`, `HKCU\Software\Sluice`, `Sluice.lnk` on the desktop and in the Start Menu, and `%LOCALAPPDATA%\Sluice`. No `sluice.exe` or `sluice-host.exe` is running. The sandboxed install test must leave all of them absent again.

### Decisions (made under the delegation)

Facts are from the Tauri bundler's own template (`tauri-bundler 2.10.6`, `nsis/installer.nsi` and `utils.nsh`) and from the code.

- **W1. NSIS, per user, no administrator rights.** This is the configured target. The installer needs no UAC prompt, and the browser keys it writes are per user (HKCU), as the host's design expects.
- **W2. Install folder: the template's default, `%LOCALAPPDATA%\Sluice`.** That is also Sluice's data folder (`sluice.db`, `logs`).
  - The uninstaller deletes only the files it installed. It then runs a non-recursive `RMDir`, so the download list and the logs survive an uninstall, as the README promises. Downloaded files are never there.
  - Rejected: a custom NSIS template to install elsewhere, which means maintaining a fork of the template; and moving the data folder, which is a change to the app.
- **W3. The browser host ships as a Tauri sidecar** (`bundle.externalBin`), so it lands next to `sluice.exe` as `sluice-host.exe`. The host starts the app from its own folder (`crates/host/src/launch.rs`, `app_path_next_to`).
- **W4. Host manifests ship as installed files next to the host,** with a `path` relative to the manifest (`sluice-host.exe`). Chrome and Firefox both accept a relative path on Windows. An install hook (`NSIS_HOOK_POSTINSTALL`) points the three HKCU keys at them. An uninstall hook (`NSIS_HOOK_PREUNINSTALL`) deletes each key only while it still points at this install, so it never removes another registration.
  - Checked 2026-12-04: Chrome's docs say that on Windows the path "can be relative to the directory in which the manifest file is located". MDN says the same for Firefox, where it works since Firefox 50 (bug 1281995). The live test proves it for Edge.
  - Rejected: building the JSON in NSIS with the absolute path, which needs backslash escaping in NSIS; and registering from the app at each start, which writes the registry at runtime and leaves keys behind after an uninstall.
- **W5. The extension ships as installed files** in `%LOCALAPPDATA%\Sluice\extension`, for **Load unpacked** (Chrome, Edge) or **Load Temporary Add-on** (Firefox). Its id comes from the public key in the manifest, so it matches the host manifest. A store listing is outward-facing and out of scope.
- **W6. Installer-only settings live in `app/src-tauri/tauri.installer.conf.json`,** passed to `cargo tauri build --config`. That file holds the sidecar, the installed files, the hooks and the publisher. `tauri-build` checks that sidecars and resources exist when it builds, so with them in `tauri.conf.json`, `cargo build`, `cargo test` and clippy would fail on a fresh clone. A script, `scripts\build-installer.ps1`, builds the pieces in order.
- **W7. Publisher "Sluice".** Without one the template takes `sluice` from the identifier. The remembered install location lives under `HKCU\Software\<publisher>\Sluice`, and a silent uninstall leaves it, so the test removes it.
- **W8. Unsigned.** There is no code-signing certificate, so Windows SmartScreen warns when a downloaded copy is run ("Windows protected your PC" → More info → Run anyway). A copy built on the same PC has no Mark of the Web and runs without the warning. The README says so. Signing needs a certificate the owner buys or a signing service, which is an open-source-preparation question.
- **W9. WebView2: the template's default (`downloadBootstrapper`).** This PC has it with Edge. On a PC without WebView2, the installer fetches Microsoft's bootstrapper, and the README says so.

**Fields:**
- `questions_asked`: false. The owner delegated these choices and asked not to be asked.
- `answers_received`: true, from the owner's request, the delegation and the facts above.
- `ambiguities_resolved`: true. W1 to W9 are recorded with their reasons.

## Step 2 — Pre-Deploy Checklist (@devops)

What ships is commit `90f81f7` on `transfer-engine`. Each item below was checked against it, not assumed.

| Item | Result |
| --- | --- |
| All tests passing on the branch | Yes, run on `90f81f7` on 2026-12-04: `cargo test --workspace -- --include-ignored` 519 passed and 0 failed (20 suites), `npm test` 54 of 54 |
| No uncommitted changes | Only this plan file, which is not part of the build |
| Environment variables for the target | None. The installed app needs no variable. `SLUICE_DATA_DIR`, `SLUICE_DOWNLOAD_DIR`, `SLUICE_PIPE` and `SLUICE_LOG` are optional overrides for tests and experiments (README, "Environment variables") |
| Migration scripts identified and ordered | `0001` to `0003` in `crates/engine/src/store/sql`, run by the app at start (Step 3) |
| Breaking changes communicated | None for a user. The host name, the extension id and protocol version 1 are unchanged. The installer replaces a development registration of the host, if there is one |
| Rollback plan defined | Below |
| Feature flags | None in this project |
| No hardcoded secrets in the diff | `90f81f7` was scanned before the commit: no key, password, token, `.env`, `.pem` or `settings.local.json`, and no profile path in the evidence. The installer files of this flow are scanned again before their commit |

**Deploy instructions (Go).** The installer is built by the work of this flow:
1. `tauri.installer.conf.json` (W6) holds the sidecar, the installed host manifests and extension, the hooks file and the publisher.
2. `installer-hooks.nsh` (W4) registers and unregisters the browser host.
3. `scripts\build-installer.ps1` builds, in order:
   - the extension (`npm ci`, `npm run build`);
   - the release host;
   - the copy of the host under its sidecar name;
   - `cargo tauri build --config tauri.installer.conf.json`.

   The result is `target\release\bundle\nsis\Sluice_0.1.0_x64-setup.exe`.
4. `scripts\live\installer-check.mjs` installs it silently into a throwaway folder and checks it live (Step 5). It was written first, and runs RED against an installer built from the current settings.

**Rollback plan:**
- **When to use it:** the installer fails, the installed app does not start, the browser cannot reach the host, or a download fails that works from the development build.
- **How:** Settings → Apps → Sluice → Uninstall, or run `%LOCALAPPDATA%\Sluice\uninstall.exe`.
  - The uninstall removes the program, its shortcuts and the three browser registrations that point at it.
  - It keeps `sluice.db` and `logs` in `%LOCALAPPDATA%\Sluice`.
  - The development setup then works again with `scripts\register-dev-host.ps1 -HostPath target\release\sluice-host.exe`.
- **Data:** the database is opened by the same version that created it, so there is no data rollback. A build older than migration 3 refuses a newer database rather than damaging it (`migrate.rs`: "A database from a newer build is refused, never downgraded").

**Fields:**
- `go_no_go`: go.
- `blockers`: none.
- `migration_scripts`: `0001_init.sql`, `0002_name_locked.sql` and `0003_streams.sql`, applied by the app.
- `rollback_plan`: as above.

## Step 3 — Migration Scripts (@data-migrator)

The migrations are SQL files compiled into `sluice.exe`. `store/migrate.rs` applies them when the app opens its database. Nobody runs them by hand.

- **Order:** `0001_init.sql`, then `0002_name_locked.sql`, then `0003_streams.sql`, by `PRAGMA user_version`. Each runs in its own transaction, which also sets `user_version`, so a crash midway leaves the database at the last complete version.
- **Idempotency:** only versions above `user_version` run. A second start applies nothing. Tested by `store.rs` `migrations_apply_once`.
- **Before and after:**
  - Version 1 rows get locked names: `version_1_rows_get_locked_names`.
  - Version 2 rows stay file downloads, with `stream` NULL and `parts_done` 0: `version_2_rows_stay_file_downloads`.
  - A database from a newer build is refused: `newer_database_is_refused`.
  - All four tests were among the 519 passing on `90f81f7` today.
- **Runtime:** milliseconds. This PC has no database, so the first start creates one at version 3. An older database holds one table of downloads, and `0003` only adds columns, which SQLite does without rewriting rows.
- **This deployment:** no existing database on the target PC (`%LOCALAPPDATA%\Sluice` is absent). The installer check keeps its database in a throwaway folder.

**Fields:**
- `scripts_verified`: true, through the four store tests above, run today.
- `run_order`: `0001_init.sql`, `0002_name_locked.sql`, `0003_streams.sql`.
- `rollback_per_script`:
  - `0001_init.sql`: none needed. It creates the schema of a new database; deleting `sluice.db` undoes it.
  - `0002_name_locked.sql`: not reversible in place (ADR 0002: the lock cannot be undone row by row). A copy of `sluice.db` taken before the upgrade is the way back.
  - `0003_streams.sql`: an older build refuses a version 3 database and leaves it unchanged. A copy of `sluice.db` taken before the upgrade is the way back. The added columns are NULL or 0 for every file download.

## Step 4 — Deploy (@planner)

For this target, deploying means building the installer, which the delegation lets this session do. The human part is the owner running it, which is Step 6.

Files added by this flow:
- `app/src-tauri/tauri.installer.conf.json` (W6): the publisher, the sidecar `binaries/sluice-host`, the two host manifests and `../../extension/dist` as installed files, and the hooks.
- `app/src-tauri/installer/hooks.nsh` (W4): `NSIS_HOOK_POSTINSTALL` writes the three HKCU keys. `NSIS_HOOK_PREUNINSTALL` deletes each key only while it still points at `$INSTDIR`.
- `app/src-tauri/installer/sluice-host.chromium.json` and `sluice-host.firefox.json`: `"path": "sluice-host.exe"`, with the extension id `bncghnghjmcmgojnpjkobbakmgkebakb` and the gecko id. The installer check compares both with `extension/manifest.json`.
- `scripts/build-installer.ps1`: the extension, the release host and its sidecar copy (in `.gitignore`), then `cargo tauri build --config src-tauri/tauri.installer.conf.json`.
- `scripts/live/installer-check.mjs`: Step 5's check.

The build ran on 2026-12-04 with exit 0 and produced `target\release\bundle\nsis\Sluice_0.1.0_x64-setup.exe`. It is 6.6 MiB, against 5.77 MiB without the host and the extension, and its SHA-256 is `902cf89175bb55963c679270cf24ab0213a71da17f87dbcc34027e2fa19c7e32`. The first bundle build downloaded Tauri's NSIS 3.13 and `nsis_tauri_utils` 0.5.3 from Tauri's GitHub releases and checked their hashes.

**Fields:**
- `questions_asked`: false. The delegation covers building, and nothing outward-facing happened.
- `answers_received`: true. The steps are as planned in Step 2.
- `ambiguities_resolved`: true.

## Step 5 — Post-Deploy Verification (@devops)

`node scripts/live/installer-check.mjs` installs the installer silently into a throwaway folder (`/S /D=`). It uses it the way a user would, through a real Edge, then uninstalls it and puts Sluice's own keys and shortcuts back as they were. It was written before the installer files, and RED against an installer built without them.

| Run | Result |
| --- | --- |
| RED 1 and 2 (installer without this flow's files) | 7/15 and 8/16: no host, no manifests, no extension, no registration. RED 1 also showed a fault in the check: it installed into the 8.3 temp path, so the uninstaller's shortcut test never matched, and two shortcuts into the run's folder stayed. They were removed by hand after checking their targets. The check now uses the long path, which NSIS accepts unquoted and last, and its clean-up removes any shortcut a failed run leaves |
| GREEN 1 and 2 | 24/29: everything installed and registered, and the uninstall was clean. The Edge round trip got no answer: the check's first DevTools call to a service worker still starting goes unanswered, which `browser-e2e.mjs` already works around |
| GREEN 3 and 4 | 30/30 each, after the check polls the worker until it answers |

What GREEN shows:
- The installer is silent and exits 0. The installed files are right: the app, the host, both manifests with a relative `path` and only Sluice's ids, and the extension with the repository's key.
- The keys of Chrome, Edge and Firefox point at the installed manifests, and Windows lists Sluice under installed apps.
- **Health check:** Edge, with a throwaway profile and the installed extension, reached the installed host through the registry and the relative manifest (`welcome`). An `offer` made the host start the installed `sluice.exe`, which accepted it (`download_id` 1). It downloaded 256 KiB from 127.0.0.1 with the SHA-256 matching, and Windows marked the file `ZoneId=3`.
- `--quit` ended the app, and closing Edge ended the host. Nothing ran from the install folder afterwards.
- The silent uninstall removed every installed file, the three keys, both shortcuts and the installed-apps entry. Nothing was written to `%LOCALAPPDATA%\Sluice`.
- The template keeps `HKCU\Software\Sluice\Sluice`, its remembered install location (known, W7), which the check deletes.
- Afterwards, every key and shortcut was as it was before (none), and the leftover work folders of the failed runs were removed after checking that nothing ran from them.

Evidence: `.claude/evidence/windows-installer/installer-check.md` holds the runs table and the GREEN 4 transcript.

**Fields:**
- `health_check_passed`: true, from GREEN 3 and GREEN 4: the round trip through the installed host and app, and the downloaded file read back from disk.
- `error_spike_detected`: false. Every step of the passing runs succeeded: the offer was accepted, the file arrived whole and marked, and the app quit cleanly. The app's log was not read; the passing runs deleted their work folder with it. The only failures were the check's own, explained above.
- `migrations_verified`: true. The installed app created its database at version 3 in the throwaway data folder and downloaded into it. The store tests cover the upgrade paths (Step 3).

## Step 6 — Post-Deploy Confirmation (@planner)

The installer is ready for the owner. It is at `target\release\bundle\nsis\Sluice_0.1.0_x64-setup.exe` (SHA-256 `902cf89175bb55963c679270cf24ab0213a71da17f87dbcc34027e2fa19c7e32`), and anyone can rebuild it with `scripts\build-installer.ps1`. The README's new "Install with the installer" section says how to install, update and uninstall.

Installing it into the owner's own profile is the owner's action, not this session's. The check proved the same steps in a throwaway folder (Step 5). The owner is asked to run it, load the extension from `%LOCALAPPDATA%\Sluice\extension`, and say whether it works. A failure there is a rollback trigger (Step 2), and the flow would go to `bug-fix`.

**Fields:**
- `questions_asked`: true. The closing message asks the owner to install and confirm.
- `answers_received`: false, until the owner answers.
- `ambiguities_resolved`: true for everything this session could check.
