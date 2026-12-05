<p align="center"><img src="assets/logo.svg" width="128" alt="Mountwise logo"></p>

<h1 align="center">Mountwise</h1>

Mountwise is a Windows tray application that mounts a cloud drive as a drive letter using rclone. It works with
Google Drive, OneDrive, Dropbox and the [other storage systems rclone supports](https://rclone.org/overview/), and
is designed for keeping Cryptomator vaults in the cloud.

It monitors uploads and does not stop the drive while files are still being uploaded. It also includes a backup
tool that copies a photo gallery into dated folders, or any folder as it is, into an encrypted vault.

Mountwise is an independent project and is not affiliated with rclone, WinFsp, Cryptomator or Google. It runs
rclone and WinFsp as separate programs.

## Download

Two versions are available from [Releases](../../releases) (or from the latest successful run under
[Actions](../../actions)). Both contain the same app, and both come for regular PCs (x64) and for Windows on ARM
(files ending in `-arm64`, for Snapdragon laptops and other ARM PCs).

- **Mountwise-Setup.exe** installs Mountwise for the current user, without administrator rights, with a Start
  menu entry, an optional sign-in shortcut and an entry in *Settings > Apps*. It also offers to install WinFsp.
  Logs and other data go to `%LOCALAPPDATA%\Mountwise`, and rclone uses its usual setup file,
  `%APPDATA%\rclone\rclone.conf`, so an existing rclone setup on the PC is used as it is. When a new
  version is out, *Update now* on the Home page downloads it, checks it against the published checksum and installs
  it. Mountwise closes for a few seconds while the drives keep running, so uploads are not interrupted. Running a
  newer setup by hand works too; settings are kept. Uninstalling keeps the upload cache and a copy of the settings, which a
  later installation picks up again.
- **Mountwise-portable** is a folder that runs from anywhere, including a USB drive, and keeps everything inside
  itself. Extract it to any folder and run `Mountwise.exe`. The folder contains:

```
Mountwise\
  Mountwise.exe          the app
  rclone.exe             rclone (checked against rclone's published checksums)
  setup\winfsp-*.msi     the official WinFsp installer (signature checked)
  config.json            settings, created on first run
  rclone\rclone.conf     your remotes and logins, created on first Start
  data\                  logs, upload cache, temp files
  licenses\              licenses of everything bundled
```

All data stays in this folder. Nothing is written to AppData or the registry, and every build verifies this.
The exceptions are all optional: the *Start at sign-in* shortcut, the taskbar jump list and notifications with
buttons (both off by default in the portable copy, since Windows keeps them in the user profile), and
[WinFsp](https://winfsp.dev), the driver that makes the drive letter possible. Drivers must be installed, so if
WinFsp is missing, Mountwise offers to install it from `setup\`. This is needed once per PC.

**First run:** a setup wizard checks each requirement and shows what is missing: WinFsp, rclone, the cloud login,
the drive letter, and optionally Cryptomator and starting with Windows. To connect a cloud, choose Google Drive,
OneDrive, Dropbox or pCloud and press *Sign in*; the browser opens for the login and the wizard notices when it is
done. If rclone is already set up on this PC, the wizard offers to copy that setup into the folder instead. The
wizard can be opened again from the Health page.

Note that `rclone\rclone.conf` contains your cloud login. Anyone with a copy of the folder can access your cloud
storage, so keep it private or protect it with a password (see below). Do not delete `data\cache` while files are
waiting to upload; they are uploaded the next time the drive starts.

**Updating the portable copy:** *Update now* downloads the new version, checks it against the published checksum and
replaces `Mountwise.exe` while the drives keep running. Replacing `Mountwise.exe` by hand works too. Settings and data
are kept. rclone can be updated from the main window with *Update rclone*.

**Installing from the portable folder:** `Mountwise.exe --install` does the same as the setup, using the copy in the
folder.

Settings from GDrive Mount 2.x can be reused by copying the old `config.json` into the folder.

## Using it

The tray icon shows the current state:

| | |
|---|---|
| <img src="assets/tray-stopped.png" width="24"> | Stopped |
| <img src="assets/tray-busy.png" width="24"> | Starting or stopping |
| <img src="assets/tray-ok.png" width="24"> | Running, nothing left to upload |
| <img src="assets/tray-uploading.png" width="24"> | Uploading (hover for file count and speed) |
| <img src="assets/tray-error.png" width="24"> | Error (open the window for details) |

Left-click (or <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>M</kbd> anywhere in Windows) opens a small pop-up with the
drive status, upload progress, vaults and quick actions. Right-click opens the menu. The main window has these
pages:

- **Home:** drive status, cloud storage, last backup, vaults and recent activity.
- **Vaults:** the Cryptomator vaults on the drive, whether each is unlocked and whether it locks when idle.
- **Backup:** photo and folder backups into a vault, with a history of past backups and their reports.
- **Uploads:** files waiting to upload, failed uploads (with *Retry now*) and the upload speed.
- **Health:** a checklist of everything Mountwise depends on, with a button to fix each problem found.
- **Settings:** all options, grouped by topic.

Everything works with the keyboard too: Tab moves between controls, Enter or Space activates them, the arrow keys
change choices such as the upload speed, and Esc closes the tray pop-up. Closing the window keeps the app running
in the tray. The taskbar icon's right-click menu (jump list) offers
*Open drive*, *Back up now*, *Lock all vaults*, *Uploads* and *Health*; the same actions are available as
command-line options (`--open-drive`, `--back-up-now`, `--lock-vaults`, `--uploads`, `--health`). The shortcut
can be changed or turned off in Settings.

**More than one cloud:** *Add cloud...* under Settings > Clouds adds another cloud, for example OneDrive next to
Google Drive. Each cloud gets its own drive letter, tray icon, window, upload cache and settings, and all of them
run at the same time. They share the rclone setup, so a login only has to be made once. When Mountwise starts, it
starts the other clouds too. Their settings and logs are kept in `data\profiles\<name>`, and
`Mountwise.exe --profile <name>` opens a specific one. With more than one cloud, each tray icon shows its drive
letter.

Built-in safeguards:

- *Exit* in the tray menu always shuts down safely, without questions: a running backup is stopped (it continues
  where it stopped next time), the vaults are locked, Mountwise waits until every file is uploaded, then unmounts
  the drive and closes. While it waits, *Keep running* on the Home page cancels the exit. If uploads are paused, it
  doesn't wait: the files stay in the local cache and upload after the next start. `Mountwise.exe --exit` does the
  same from a script.
- Stop waits until uploads have finished, or offers to stop automatically once they have.
- *Paused* on the Uploads page really pauses: every queued upload is held in rclone, so nothing leaves the PC until
  you resume, and the pause is kept if Mountwise restarts. Uploads also pause by themselves on metered connections
  (such as a phone hotspot) and in battery saver, and continue when that ends; *Upload anyway* overrides it. Both
  can be turned off in Settings.
- When the PC goes offline, files wait in the local cache and one short notice says so; they upload when it's back
  online. *All uploads finished* is only announced after larger uploads (10 files or a minute of uploading), and
  failed uploads are announced once, then at most every half hour while the number keeps growing.
- If you shut down or sign out mid-upload, Windows shows "N files still uploading" and allows you to wait.
- Idle sleep is blocked while uploading. Closing the lid or choosing Sleep still works.
- If rclone crashes, it is restarted (up to 3 times in 10 minutes) and pending uploads resume.
- Warnings are shown when cloud storage reaches 90% and again below 1 GB free, when the cloud login stops
  working, and when the disk holding the upload cache runs low.
- A monthly read-only check looks for duplicate file names, which Google Drive allows and which can confuse
  Cryptomator. You are only notified if duplicates are found.
- After a crash or power loss, unfinished uploads remain in the cache and continue on the next start.
- When Mountwise starts at sign-in before the network is ready, the drive waits for the internet instead of
  failing, and starts as soon as the PC is online.
- When Windows shuts down, vaults are locked and the drive is stopped cleanly before other programs close. If
  Mountwise itself is closed by force, a small watchdog process locks the vaults and unmounts the drive.
- **Ransomware guard:** if 100 or more existing files on the drive are changed, renamed or deleted within a
  minute, uploads are paused (held, as above) so the cloud copies are not overwritten, and a warning with
  *Resume uploads* appears. The warning and the pause stay until you resume, even across restarts. New files, and
  changes made by Mountwise's own backups, do not count.

### Keep available offline

Normally only files that were opened recently are on the PC; everything else is downloaded when it is opened.
Folders added under *Keep available offline* in Settings are copied to the local cache and kept up to date: once a
day, while the drive runs, the internet is available and uploads aren't paused, Mountwise reads every file in them
so rclone keeps a current copy. Files that are already on the PC are read from the disk, which is quick. A folder
can be on the drive itself or in a Cryptomator vault on it (unlocked, so it can be read).

These folders count towards the local cache. Settings and the Health page show how much they hold, and a warning
appears when they are larger than the cache size, because rclone would then remove some of them to make room.
Removing a folder from the list doesn't delete anything; its files leave the cache when space is needed.

## Cryptomator

The main window lists the vaults stored on the drive (read from Cryptomator's settings) and shows which are
unlocked. If you exit Mountwise while a vault is unlocked, Mountwise locks your vaults first. It does the same
before the drive stops. A vault that is unlocked on the drive itself is always locked before the drive is unmounted;
locking other vaults on exit can be turned off in Settings.

Cryptomator does not provide a way for other programs to lock a vault, but it locks all vaults when it closes
normally. Mountwise therefore asks Cryptomator to close through the Windows Restart Manager, as installers do,
and confirms that it has closed. As a result, all vaults are locked, including those not on this drive. If
Cryptomator does not close within 15 seconds, Mountwise asks before force-closing it; when you exit Mountwise, it
force-closes Cryptomator without asking. Force-closing still locks the vaults, but a file being written at that
moment could be damaged.

The Vaults page can save a **recovery kit** for each vault: a copy of the vault's key files (`vault.cryptomator`
and `masterkey.cryptomator`) with instructions, in a folder you choose. If the vault's own key files are ever
damaged, copying them back restores access with the vault password. The Health page lists vaults without a kit.

Recommendations:
- Disable Cryptomator's own start-at-login and enable *Open Cryptomator when the drive is ready* instead, since
  vaults on the drive are not available until it is mounted.
- Enable *Lock when idle* for each vault in Cryptomator as an additional safeguard. The window lists vaults
  without it.

## Backup

*Backup...* copies files from the PC into a Cryptomator vault. Cryptomator encrypts them and Mountwise uploads
them. There are two modes:

- **Photos and videos** sorts a gallery into folders by date (described below).
- **A folder, as it is** copies any folder, such as Documents, keeping its folders and file names. When a file has
  changed since the last backup, the new version replaces it and the previous version is kept in
  `.mountwise\versions\<date and time>`. Old versions are kept for 90 days by default (30 days, a year or forever
  can be chosen on the Backup page) and removed by a later backup, so a large file that changes often doesn't fill
  the cloud. Files deleted from the PC stay in the backup.

Each mode remembers its own source and destination. *History* on the Backup page lists past backups with what was
copied, changed, moved or failed, and opens each backup's report.

*Restore files* on the Backup page brings files back from a backup. Choose the backup and the version (the latest,
or the files as they were before an earlier backup changed them), search by name or folder, and tick the files.
*Restore to a folder...* copies them into a folder of your choice, keeping their folders. For a folder backup,
*Restore to the original place* puts them back where they came from. Restoring never overwrites anything: a file
that is already there is kept next to the restored one as `name (before restore).ext`, and a restore into a folder
that already has the file adds `(restored)` to the new copy's name. A backup inside a vault can only be restored
while the vault is unlocked.

*Check backup* on the Backup page reads back a sample of up to 300 backed-up files (at most 2 GB) and compares
each one with the checksum recorded when it was backed up, so missing or damaged files are found before they are
needed. Every backup destination is also checked this way once a month, and the Health page shows the result.

*By itself* on the Backup page runs backups automatically every day, week or month. A backup runs when it is due,
the drive is on, uploads aren't paused and the destination is available (for a vault, that means it is unlocked).
It only applies to a folder that has been backed up to that destination once by hand. If a backup is due but the
vault is locked, Mountwise reminds you once a day, with *Back up now*.

### Photos and videos

1. Choose the gallery folder, e.g. `Pictures`, a phone's `DCIM` folder or a Google Takeout export.
2. Choose the destination inside the unlocked vault, e.g. `E:\Photos`. The window warns if the folder is not
   inside a vault, as the photos would then be uploaded unencrypted.
3. Choose a folder structure:

   | Structure | Example |
   |---|---|
   | Year \ Month | `2024\2024-05 May\IMG_1234.jpg` |
   | Year \ Month \ Day | `2024\2024-05 May\2024-05-12\IMG_1234.jpg` |
   | Year \ Day | `2024\2024-05-12\IMG_1234.jpg` |
   | Year \ Month number \ Day number | `2024\05\12\IMG_1234.jpg` |
   | Year \ Month name \ Day number | `2024\May\12\IMG_1234.jpg` |
   | Year \ Month number and name \ Day number | `2024\05 May\12\IMG_1234.jpg` |
   | Year \ Month name | `2024\May\IMG_1234.jpg` |
   | Month | `2024-05 May\IMG_1234.jpg` |
   | Day | `2024-05-12\IMG_1234.jpg` |
   | Year | `2024\IMG_1234.jpg` |
   | Year \ Camera | `2024\Apple iPhone 13\IMG_1234.jpg` |

   Custom patterns can use `{year}` `{month}` `{month_name}` `{month_folder}` `{day}` `{date}` `{quarter}`
   `{camera}`, for example `{year}\{month_name}\{day}`. Month folders can be named `2024-05` or
   `2024-05 May`. Screenshots and WhatsApp, Telegram and Signal images can be kept in separate folders.
4. Click Preview to see where each file will go, how each date was determined, and whether the backup fits in
   your cloud storage (including encryption overhead). Nothing is copied until you click *Start backup*.

Dates are determined from, in order of priority: EXIF, the video's own metadata, Google Takeout `.json` files, the file name
(`IMG_20240512_143000`, `PXL_...`, `Screenshot_...`, WhatsApp names and others). For videos, the local recording
time stored by the device is preferred, so a video recorded just after midnight is filed under the correct day.
Live Photos, RAW+JPG pairs and `.aae`/`.xmp` edits stay together.

Files with no date from any of these sources are kept apart from the dated ones, in an `Undated` folder. The
*No date* option decides how they are arranged there:

| No date | Example |
|---|---|
| Undated folder, sorted by file date (default) | `Undated\2024\2024-05 May\scan001.jpg` |
| Undated folder, keeping their folder names | `Undated\Old Scans\scan001.jpg` |
| By file date, mixed with the others | `2024\2024-05 May\scan001.jpg` |

The file date is the date the file was last modified, which is often the day it was copied or downloaded rather than
the day the photo was taken. Files without a usable file date keep their folder names. The folder name can be
changed with `BackupUndatedFolder` in `config.json`.

### Setting dates yourself

If you know when undated pictures were taken, click *Set dates...* after the preview. The window lists every
picture without a date, grouped by folder, with a preview of the selected one. Enter a date and, optionally, a time
in your own time zone: `2015`, `2015-07`, `2015-07-14` or `2015-07-14 18:30` (`14.07.2015` also works). Then click
*Apply to selected* or *Apply to whole folder*. *Next without a date* steps through the remaining pictures one by
one.

- Pictures go as deep into the folder structure as the date allows: a year alone gives `2015\`, a year and month
  gives `2015\2015-07 July\`.
- When a time is given, the backup copy's file date is set to it, so Explorer and photo viewers sort it correctly.
  Your original files are never changed.
- The dates are saved inside the backup in `.mountwise\dates.json` and matched by file content, so they apply to
  every later backup, from any PC, even if the files are renamed.
- Pictures that an earlier backup put in `Undated` are moved to their new folder on the next backup.

### Skipping files

The *Skip* box takes rules separated by `;`. A rule is matched against file and folder names, without regard to
case, and can use `*` and `?`. A rule with a `\` matches the end of a path, e.g. `WhatsApp\Sent`. The default is
`Thumbs.db; desktop.ini; .DS_Store; *.tmp; ~$*`. Hidden and system files and folders, including names starting with
a dot, are skipped unless you untick that option. Phone thumbnail and trash folders (`.thumbnails`, `.trashed-*`)
are always skipped. The preview lists everything that is left out and why.

### Data safety

These apply to both modes:

- The files you back up are only read, never modified. This is verified in CI.
- Each file is copied under a temporary name, read back and verified by SHA-256, and only then renamed.
- Existing files are never overwritten. In photo mode, a different photo with the same name becomes
  `IMG_1234 (2).jpg`. In folder mode, the previous version is moved to `.mountwise\versions` first.
- In photo mode, a file is skipped as a duplicate only when both its name and its content match.
  `IMG_1234 copy.jpg` with identical content is backed up as a separate file.
- An index at `.mountwise\index.jsonl` in the backup records completed files, so an interrupted backup resumes
  where it stopped and later runs are fast.
- Copying pauses while more than 2 GB is waiting to upload, while the cache disk is nearly full, or while the
  vault is locked.
- After copying, Mountwise waits for the uploads to finish and can then lock the vaults. A report is saved in
  `.mountwise\reports`.

The backup can also run without the window, for example from Task Scheduler:

```
Mountwise.exe --backup "C:\Users\me\Pictures" "E:\Photos"
Mountwise.exe --backup --folder "C:\Users\me\Documents" "E:\Documents"
```

It uses the options in `config.json` (add `--folder` or `--photos` to choose the mode) and exits with code 0 when
all files were backed up.

## Password for the rclone config

*Password for the rclone setup...* in the tray menu encrypts `rclone.conf` with rclone's own config encryption.
Mountwise asks for the password when the drive starts and keeps it in memory only, unless you tick
*Remember on this PC*: then it is stored encrypted with Windows' own data protection, readable only by your Windows
account on this PC. If the password is lost, rclone
has to be set up again. This protects the cloud login only; vaults are encrypted separately by Cryptomator.

## Settings

Most options are available on the Settings page. *Edit config.json* opens the file for advanced options
(`RcloneConfig`, `CacheDir`, `LogFile`, `TempDir`, `CacheMaxAge`, `RcPort`, `QuotaWarnPercent`, `RclonePath`,
`CryptomatorPath`, `ExtraArgs`, `MassChangeLimit`). Relative paths are relative to the app folder.

| Setting | Default | |
|---|---|---|
| rclone remote | `gdrive:` | a subfolder works too, e.g. `gdrive:Vaults` |
| Drive letter | `G:` | |
| Drive name | `Google Drive` | also used in messages |
| Parallel uploads | `8` | higher values help with many small files |
| Upload speed limit | none | one speed, or different speeds by time of day (for example 5 MB/s from 08:00, no limit from 23:00) |
| Local cache size | `20G` | files waiting to upload are never removed |
| Keep free on disk | `10G` | |
| Wait before uploading | `10s` | |
| Shortcut for the tray pop-up | `Ctrl+Alt+M` | empty to turn it off |
| Pause uploads when many files change at once | on | the ransomware guard; `MassChangeLimit` sets the number of files |

## Moving to a new PC

*Save to a file...* under *Move to a new PC* in Settings saves the settings, every cloud and the rclone setup
(which holds the cloud login) to one `.mwsettings` file. The file is encrypted with AES-256-GCM using a password
chosen when saving (at least 8 characters, stretched with PBKDF2-SHA256), so it can travel on a USB stick or by
email. Without the password the file can't be opened, and nothing in it can be recovered.

On the new PC, choose *Open a file...* in Settings, or *Moving from another PC?* in the first-run window, and enter
the password. Mountwise shows what the file holds before using it. Folders that only make sense on the old PC
(cache, logs, the rclone and Cryptomator locations) are set for the new PC, so the file works for both the portable
and the installed version. The settings that were there before are kept in `before-import <date and time>` in the
data folder. The drive must be stopped to open a settings file, and a remembered rclone setup password is
forgotten, since the rclone setup may have changed. Backup folders are taken over as they were, so check them on the
Backup page if they are in a different place on the new PC. WinFsp and Cryptomator still have to be installed there;
the first-run window checks them.

## Troubleshooting

- **Login expired:** run `rclone config reconnect gdrive:`. When using your own Google OAuth client, set its
  publishing status to *In production* in Google Cloud Console; in *Testing* mode, Google ends the login every 7 days.
- **Other problems:** open the Health page first. For details, see the log (`data\Mountwise.log`).
- **A vault is not shown as unlocked:** detection works for vaults mounted as a drive letter or into a folder
  listed in Cryptomator's settings. If in doubt, lock the vault manually.

## Recommended first test

CI tests mounting, uploading, crash recovery and stopping on Windows, but it cannot test your cloud login or your
Cryptomator setup. Before relying on Mountwise, run through these steps once:

1. Start the drive, unlock a vault, copy some photos into it and wait for the green icon.
2. Exit Mountwise with the vault unlocked. Cryptomator should close and the vault should be locked.
3. Start again, copy a large folder and press Stop during the copy. The drive should stop only after all files
   are uploaded.
4. Open the vault on another device and check that the photos are there.

## Uninstalling

Portable: stop the drive, exit the app and delete the folder, after making sure nothing is still uploading.
Installed: uninstall from *Settings > Apps*. The cache and logs are kept, as the cache may contain files that have
not been uploaded yet.

## Network

Besides your cloud storage, Mountwise contacts `downloads.rclone.org` and `api.github.com` once a day to check for
updates. Both checks can be disabled in Settings. No other data is sent.

## Building

Requires [Rust](https://rustup.rs). On Windows:

```
cargo test
cargo build --release
```

On Linux, the app can be cross-compiled with MinGW (`rustup target add x86_64-pc-windows-gnu`, install
`gcc-mingw-w64-x86-64`, then `cargo build --release --target x86_64-pc-windows-gnu`). Tests run on any platform.

The portable package and the setup (`packaging/Mountwise.iss`, built with [Inno Setup](https://jrsoftware.org/isinfo.php))
are built by `.github/workflows/build.yml`, which also runs the end-to-end tests, including installing, updating and
uninstalling the setup. Every push to `main` that passes every build and test is published as a new release. The
version goes up by itself: one above the latest release (1.0.0, 1.0.1, 1.0.2, ...), or the version in `Cargo.toml` when
that is higher, so a new minor or major version only needs `Cargo.toml` raised. A release can also be published by hand from *Actions > Build > Run workflow* with a version such as `v1.1.0`. The
release gets the portable zips, the setups and
`SHA256SUMS.txt`, which the in-app updater checks. The run also produces ready-to-submit
[winget](https://github.com/microsoft/winget-pkgs) manifests as the `winget-manifests` artifact. When the repository has a `WINGET_TOKEN` secret (a GitHub token with the `public_repo` scope), the run also
submits them to winget-pkgs as a pull request.

Icons are generated by `python3 tools/make_icons.py assets` (needs Pillow).

## License

GPL-3.0, see [LICENSE](LICENSE). The portable package also includes rclone (MIT), the unmodified WinFsp installer
(GPLv3 with the FLOSS exception, source linked in `licenses\winfsp-source.txt`) and the licenses of the Rust
libraries used (`licenses\rust-libraries.txt`).
