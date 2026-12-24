# Install, update and go back

Both downloads are on the [latest release](https://github.com/OpenVFXStudio/Open-VFX-Studio/releases/latest).

## Windows

1. Run `Open-VFX-Studio-Setup-<version>.exe`. It installs for your user only and needs no administrator.
2. The installer is not signed yet, so Windows may say "Windows protected your PC". Choose **More info**, then **Run anyway**.

Where **Smart App Control** is on (some Windows 11 PCs), Windows may block OVS completely, with no exception for a single app. There OVS has to wait until it is signed.

**Updates.** OVS downloads a new version in the background, tells you, and installs it when you press **Update** or close OVS. Turn on **Get beta versions** in Settings to try new features early.

## Mac

<!-- open: these steps come from macOS's own texts; go through them once by hand before publishing -->

1. Open `Open-VFX-Studio-<version>-arm64.dmg` and drag **Open VFX Studio** onto **Applications**.
2. Open it from Applications. OVS has no Apple certificate, so macOS says **"Open VFX Studio" Not Opened**. Press **Done**, not Move to Trash.
3. Open **System Settings › Privacy & Security**, scroll down to **"Open VFX Studio" was blocked to protect your Mac** and press **Open Anyway**. macOS may ask once more; confirm with your Mac's password.

After that it opens like any other app.

**Updates.** OVS tells you when there is a new version, and the button opens its download page. Steps 2 and 3 come again with each version, and macOS may ask again for the screen, the microphone and the camera.

## Models

OVS comes without models. You or your agent install the ones you want, into the `.ovs` folder in your user folder or onto another drive you choose in Settings. Settings also shows what each one takes, and moves them.

## Go back to an older version

1. Copy your project folders first. An older version cannot open a project that uses newer tools.
2. Turn off **Check for updates automatically** in Settings and close OVS.
3. Run the older installer from [Releases](https://github.com/OpenVFXStudio/Open-VFX-Studio/releases) without uninstalling.

0.1.9 and older can no longer download FFmpeg. They work with video only on a PC that had one of them before and still has its `.ovs\runtime\ffmpeg` folder.
