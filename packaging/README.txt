Mountwise (portable)
====================

Mounts a cloud drive (Google Drive by default, or anything rclone supports) as a drive letter,
for Cryptomator vaults, and never stops the drive while files are still uploading.

Mountwise is an independent project, not affiliated with rclone, WinFsp, Cryptomator, Google
or any cloud provider.

Everything is kept in this folder:

  Mountwise.exe          the app
  rclone.exe             rclone, which does the actual transfers
  setup\winfsp-*.msi     WinFsp's official installer (see First start)
  config.json            the app's settings (created on first run)
  rclone\rclone.conf     your remotes and cloud logins (created on first Start)
  data\                  logs, the upload cache and temporary files
  licenses\              rclone's and WinFsp's licenses

Nothing is written outside this folder, with two exceptions you choose yourself:
"Start at sign-in" puts a shortcut in Windows' Startup folder if you tick it, and WinFsp (a
driver) is installed on the PC once.

First start
-----------
1. Run Mountwise.exe and press Start.
2. If WinFsp isn't installed on this PC yet, Mountwise offers to install it from setup\.
   Windows asks for permission. Press Start again when it has finished.
3. If this PC already has rclone set up, you're asked whether to copy that setup into this
   folder. Otherwise rclone's setup opens: create a remote named "gdrive" (for Google Drive,
   choose the type "drive"). Then press Start again.

KEEP THIS FOLDER SAFE: rclone\rclone.conf contains your cloud logins. Anyone who copies the
folder can open your cloud storage. To store it encrypted, choose "Password for the rclone
setup..." in the tray menu; Mountwise then asks for the password when the drive starts.

Never delete data\cache while the app shows files waiting to upload. They upload the next
time the drive starts.

Moving the folder: press Stop, exit the app (right-click the tray icon > Exit), move the
folder, and start it again. Turn "Start at sign-in" off and on again after moving.

Updating: download the new package, then copy its Mountwise.exe over the old one (exit
the app first). Your settings, setup and data stay. rclone updates itself from the window.

More help: README.md in the project's repository.

License: Mountwise is licensed under GPL-3.0. rclone is MIT-licensed. WinFsp is GPLv3 with the FLOSS
exception (installer included unmodified; source link in licenses\winfsp-source.txt).
