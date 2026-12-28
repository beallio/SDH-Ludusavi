# SDH-Ludusavi

SDH-Ludusavi lets you back up and restore game saves right from SteamOS Gaming Mode on your Steam Deck. It includes a bundled copy of Ludusavi, so you do not need to install Ludusavi separately, and it works with both standard [Decky Loader](https://github.com/SteamDeckHomebrew/decky-loader) and the native-plugin Decky Loader fork.

Turn on **Automatic Sync** to check for a newer backup before a game starts (pausing launch and asking which save to keep if both changed) and back up your saves automatically when you quit.

![SDH-Ludusavi in Gaming Mode](assets/demo.webp?cacheBuster=29)

On supported non-Steam game pages, SDH-Ludusavi shows the latest save status right below the Play controls—or in a Steam-style fallback strip on that same page if a theme or footer covers the row. Steam Cloud games keep their normal Steam Cloud status.

![Ludusavi showing Game save up to date on the X-Men Origins: Wolverine game page](assets/native-status-row.webp?cacheBuster=28)

## Install

Before you install:

- Install [Decky Loader](https://github.com/SteamDeckHomebrew/decky-loader) on your Steam Deck.
- You do not need to install Ludusavi separately; it comes with SDH-Ludusavi.

SDH-Ludusavi is not in the standard Decky Store. Choose one of the three install options below.

### Option 1: Decky Plugins Extended (in Gaming Mode)

[Decky Plugins Extended](https://github.com/beallio/decky-plugins-extended) is a custom Decky store that includes SDH-Ludusavi. You do not need Developer Mode for this option.

1. Open the **Quick Access Menu** (`…`), select the **Decky Loader** plug icon, then open **Settings** (the gear icon).
2. On the **General** tab, set **Store Channel** to **Custom**.
3. Set **Custom Store** to:

   ```text
   https://decky-extended-plugins.beallio.com/plugins.json
   ```

4. Return to the Decky Store (the shopping bag icon), find **SDH-Ludusavi**, and select **Install**.

You can switch **Store Channel** back to your previous setting afterward; the plugin you installed stays on your Deck.

<details>
<summary><strong>Option 2: Desktop installer (no Developer Mode)</strong></summary>

Download the [SDH-Ludusavi Installer Bundle.zip](https://github.com/beallio/SDH-Ludusavi/raw/main/SDH-Ludusavi%20Installer%20Bundle.zip). You can use it for a first install or to update an existing copy.

1. Switch your Steam Deck to **Desktop Mode**.
2. Extract the ZIP directly onto the Desktop. Keep the `DeckyPluginInstaller` folder beside the **Install SDH-Ludusavi Decky Plugin** launcher on the Desktop.
3. Double-click **Install SDH-Ludusavi Decky Plugin** and approve the prompts, including your administrator password.
4. Return to Gaming Mode. If the plugin does not appear right away, restart Steam.

If double-clicking the launcher does nothing, right-click it and choose **Run**. If needed, open **Properties → Permissions** and allow it to run as a program. The installer writes a log named `Decky Plugin Installer.log` on your Desktop if you need help.

</details>

<details>
<summary><strong>Option 3: Install a release ZIP through Decky (Developer Mode)</strong></summary>

1. Download the latest stable `SDH-Ludusavi-v….zip` file from [GitHub Releases](https://github.com/beallio/SDH-Ludusavi/releases). Do **not** download the installer bundle for this option, and do not unzip the release file.
2. Open **Quick Access (`…`) → Decky → Settings → General** and turn on **Developer Mode**.
3. Open the **Developer** tab and choose **Install from Local ZIP**.
4. Select the release ZIP you downloaded and follow Decky's prompts.

The same release ZIP works with standard Decky Loader and the native-plugin Decky fork. Keep the ZIP intact when installing.

</details>

## First-time setup and everyday use

### First-time setup

1. Open **Quick Access (`…`) → Decky → SDH-Ludusavi**, scroll to **Ludusavi**, and select **Launch**. Steam opens the included Ludusavi app through a visible **Ludusavi** shortcut in your library. Choose a folder for your backups in Ludusavi, then close Ludusavi to return to Gaming Mode.
   - Ludusavi keeps its configuration in `~/.config/ludusavi`. If you used the Ludusavi Flatpak before, SDH-Ludusavi automatically copies your existing settings and game list on first run without overwriting files already in `~/.config/ludusavi` or moving your backup folder.
2. Back in **SDH-Ludusavi**, pick a game under **GAME → Select Game** and choose **Force Backup** to make its first backup. Automatic Sync cannot restore a game until at least one backup exists.
3. Under **GLOBAL**, turn on **Automatic Sync** to check for newer backups before games start and back up saves when you quit.

### Everyday Gaming Mode workflows

- **Automatic selection & drive detection:** Opening the Quick Access Menu while a tracked game is open or running selects that game automatically. Inserting an SD card or external drive refreshes the game list automatically, or you can select **Refresh Games** under **GLOBAL** anytime.
- **Restoring an older save (`Browse Backups`):** Select a game whose status is **Backup ready** and choose **Browse Backups**. You will see the backup folder path, total size, and every saved snapshot with its date, file count, size, optional comment, and `(Locked)` tag. Choose **Restore** next to the snapshot you want and confirm in **Confirm Restore**. Check the date carefully—restoring replaces your current local save.
- **Per-game sync toggle (`Sync This Game`):** Turn **Sync This Game** off under **GAME** to exclude one game from Automatic Sync without changing your other games. **Force Backup** and **Browse Backups** remain available even when Automatic Sync or **Sync This Game** is off.
- **Resolving a save conflict at launch:** If both your local save and backup appear to have changed, a **Conflict Detected** prompt pauses the game before it finishes loading. It shows the modified timestamps for **Keep Local Save** and **Restore Backup Save** along with the backup path. Choose the version you want to keep; if you dismiss the prompt, SDH-Ludusavi skips syncing instead of guessing and overwriting your save.

<details>
<summary><strong>Quick Access Menu panel guide (all controls)</strong></summary>

- **GLOBAL**
  - **Automatic Sync** — Checks for newer backups before tracked games start and backs up saves when you quit.
  - **Refresh Games** — Rescans Ludusavi's tracked games and backup status.
- **GAME**
  - **Select Game** — Choose which tracked game to inspect or manage.
  - **Status** — Current state of the selected game: **Backup ready**, **Needs first backup**, **Configured**, or **Error**.
  - **Last Operation** — Persisted summary and timestamp of the latest backup, restore, skip, or failure for the selected game (kept across reloads, separate from the recent log buffer).
  - **Force Backup** — Run an immediate backup for the selected game.
  - **Browse Backups** — Inspect and restore any saved snapshot for the selected game.
  - **Sync This Game** — Include or exclude just this game from **Automatic Sync**.
- **Notifications**
  - **All Notifications** — Master switch for all SDH-Ludusavi pop-up toasts.
  - **Manual Operations**, **Refresh Status**, **Failures and Errors**, and **Plugin Updates** — Fine-grained toast switches. Routine automatic sync progress uses the quiet on-screen status bar instead of pop-up toasts, while failures still alert you.
- **Ludusavi**
  - **Launch** — Opens the full Ludusavi desktop window inside Gaming Mode so you can change your backup folder, add custom games or save paths, lock or comment on snapshots, or adjust backup retention settings.
- **Logs**
  - **View Logs** — Recent plugin diagnostic entries.
  - **View Ludusavi Logs** — Recent output from Ludusavi itself.
  - **Debug Logging** — Turns on verbose logging while troubleshooting an issue.
- **Updates**
  - **Installed Version**, **Receive development releases**, **Automatically check for updates**, **Status**, **Update / Move to Stable / Revert to Stable**, **View Release Notes**, and **Check now**.
- **Versions**
  - Displays the installed **SDH-Ludusavi**, **Ludusavi**, and **Decky** versions.

</details>

## Understand save status messages

SDH-Ludusavi shows save status in two places: a status row below the Play controls on supported non-Steam game pages, and a compact status strip during pre-game checks (or on the same game's page after you quit if a theme or footer covers the normal row). Leaving a game page after quitting hides the post-game message while backup or Syncthing checks finish in the background; returning shows the latest active state or retained result.

A **local result** means Ludusavi checked or backed up saves on this Deck. A **remote observation** is what the plugin saw Syncthing do with the shared backup folder. A completed local backup—or even `SYNCTHING COMPLETE`—never proves that an offline device has received your save yet.

<details>
<summary><strong>Game-page status row reference</strong></summary>

| Status | What it tells you | What to do |
| --- | --- | --- |
| **Checking**, **Backing up**, or **Restoring** | Save work is in progress. | Wait for it to finish before making save changes. |
| **Up to date** | A local backup is available, a recent save check confirmed local saves are current, or a remote sync result was observed. Does **not** guarantee every offline device has the save. | If you play on another device, confirm Syncthing is up to date there too. |
| **Out of sync** | Ludusavi recognizes the game, but no backup exists yet. | Open **SDH-Ludusavi** in Decky, select the game, and choose **Force Backup**. |
| **File conflict** | Both local and backup saves changed and the plugin cannot safely choose automatically. | Read the timestamps in the **Conflict Detected** prompt before the game starts and pick the save you want to keep. |
| **Disabled** | Automatic Sync is off globally or **Sync This Game** is off for this game. | Turn on **Automatic Sync** and **Sync This Game** in Decky if you want automatic checks and backups. |
| **Not tracked** | Ludusavi does not recognize this game. | Verify or add the game in Ludusavi (**Ludusavi → Launch**), then select **Refresh Games**. |
| **Unknown** | There is not enough recent information to report a status. | Check the game in the Decky menu or select **Refresh Games**. |
| **Unable to sync** | A local save operation or Syncthing check hit a problem. A remote warning does not necessarily mean the local backup failed. | Read the extra detail below the status and check **Logs → View Logs** for Ludusavi's reason (for example, a damaged `mapping.yaml` file). |

</details>

<details>
<summary><strong>Game-launch and post-game messages</strong></summary>

- **VERIFYING GAME SAVE:** Checking saves before deciding whether to restore a backup or make a new one.
- **RESTORING BACKUP SAVE:** Restoring a newer backup before the game starts.
- **BACKING UP LOCAL SAVE:** Ludusavi is creating a backup after you quit.
- **GAME SAVE UP TO DATE:** The local check or backup finished. Alone, this does not confirm another device has received the backup.
- **SAVE CONFLICT:** Waiting for you to choose between **Keep Local Save** and **Restore Backup Save**.
- **SYNC SKIPPED — CONFLICT UNRESOLVED:** You dismissed the conflict prompt, so the plugin skipped syncing without overwriting either save.
- **SAVE SYNC DISABLED FOR THIS GAME:** **Sync This Game** is off while global Automatic Sync is on. Manual **Force Backup** and **Browse Backups** still work.
- **SYNCTHING DOWNLOADING / SYNCTHING UPLOADING:** Syncthing activity is in progress or waiting to settle on the shared backup folder.
- **SYNCTHING COMPLETE:** Before a game starts, incoming changes to the shared folder have settled on this Deck. After a backup, at least one connected device sharing the folder has caught up (other offline or slower devices may still need to sync).
- **LOCAL BACKUP SAVED - PATH NOT SHARED:** Your local backup succeeded, but Syncthing is not sharing the backup folder with any remote device.
- **LOCAL BACKUP SAVED - NO SYNCTHING PEERS ONLINE:** Your local backup succeeded, but no device sharing that folder was connected at the time. Syncthing can transfer it once a peer reconnects.
- **LOCAL BACKUP SAVED - SYNCTHING UPLOAD INCOMPLETE:** Your local backup succeeded, but monitoring ended before confirming a peer finished receiving it. Syncthing may still finish in the background.
- **LOCAL BACKUP SAVED - SYNCTHING UNAVAILABLE:** Your local backup succeeded, but the plugin could not reach Syncthing to check transfer status.
- **UNABLE TO SYNC:** The save check or operation failed or could not continue safely. Open **Logs → View Logs** if it keeps happening.

</details>

## Sync backups across devices with Syncthing (optional)

You do not need another app to keep backups on a single Steam Deck. To share saves with a PC or another Steam Deck, use Syncthing to sync **Ludusavi's backup folder**—never share a game's live save folder directly. When your Ludusavi backup folder is inside a Syncthing-shared folder, SDH-Ludusavi automatically monitors Syncthing activity around game launch and exit.

<details>
<summary><strong>Step-by-step Syncthing setup guide</strong></summary>

In the example below, the Deck keeps backups in `/home/deck/ludusavi-backup`. You can choose any path on your Deck as long as Ludusavi and Syncthing point to the **exact same folder** on the Deck.

### 1. Set up your Ludusavi backup folder on the Deck

1. In Gaming Mode, open **SDH-Ludusavi** in Decky and select **Ludusavi → Launch**.
2. Set Ludusavi's backup location to a dedicated folder such as `/home/deck/ludusavi-backup`, then close Ludusavi.
3. Back in **SDH-Ludusavi**, select a game and choose **Force Backup** so you have a first backup ready to share.

### 2. Install SyncThingy and enable its background service

1. Switch to **Desktop Mode**, open **Discover**, and install [SyncThingy](https://flathub.org/apps/com.github.zocker_160.SyncThingy).
2. Open SyncThingy once. Right-click its tray icon and choose **Open WebUI** to view Syncthing's setup page.
3. Enable the background service once so Syncthing keeps syncing in Gaming Mode: right-click SyncThingy's tray icon, open **Settings**, select **install as system service**, copy the command it gives you, run it in Konsole, and restart your Deck. See [SyncThingy's background-service instructions](https://github.com/zocker_160/SyncThingy#install-background-service) for details.
4. *(Optional)* Install a **Syncthing** plugin for Decky if you want to check connection status and manage Syncthing from Gaming Mode without switching back to Desktop Mode.

### 3. Share the backup folder with your PC or second Deck

1. In Syncthing's Web UI on your Deck, select **Add Folder**.
2. Give it a label such as `ludusavi-backup`, set **Folder Path** to the exact backup location configured in Ludusavi (for example `/home/deck/ludusavi-backup`), set **Folder Type** to **Send & Receive**, and save.
3. Install Syncthing on your PC or second Deck. Open **Actions → Show ID** on that device, then choose **Add Remote Device** on the Deck and accept the connection on both sides.
4. Share `ludusavi-backup` with the remote device and accept the shared folder on the other device, choosing a local folder path appropriate for that OS (for example `C:\Users\<you>\LudusaviBackups` on Windows—do not copy `/home/deck/...` onto a PC).
5. Install Ludusavi on that other device and point its backup folder at that synced destination folder.

See Syncthing's [Getting Started guide](https://docs.syncthing.net/intro/getting-started.html) if you need help pairing devices. Never paste a Syncthing API key or your `config.xml` into a public GitHub issue.

### 4. Verify and use multi-device sync safely

1. With both devices connected, run **Force Backup** on a game in SDH-Ludusavi.
2. Check Syncthing on both devices and wait for the shared folder to show **Up to Date**, then confirm the backup files appear on the other device.
3. Whenever you switch devices, wait for Syncthing to finish catching up before launching the game on the next device.
4. If new backups arrived from another device while your Deck was already running, choose **Refresh Games** in SDH-Ludusavi to refresh the Quick Access Menu status right away (automatic launch checks always inspect current backup files before starting a game).
5. If SDH-Ludusavi reports **PATH NOT SHARED**, verify that your Syncthing folder matches Ludusavi's backup path and is shared with your remote device. If it reports **NO SYNCTHING PEERS ONLINE**, confirm the other device is turned on, connected in Syncthing, and sharing that folder. In both cases, your local backup on the Deck is still saved.

</details>

## Customize the status bar look (optional)

By default, the Ludusavi game-page row matches Steam's built-in status bar style. If you use [CSS Loader](https://docs.deckthemes.com/CSSLoader/), SDH-Ludusavi automatically installs an **SDH-Ludusavi Status** theme that styles both Steam Cloud and Ludusavi status bars and keeps your choices across plugin updates.

<details>
<summary><strong>CSS Loader theme options & Clean Gameview compatibility</strong></summary>

Open **SDH-Ludusavi Status** in CSS Loader to configure:

- **Save Status**
  - **Default:** Keeps the standard Steam Cloud and Ludusavi bars.
  - **Clean View:** Gives both bars a translucent dark background matching the play controls.
  - **Custom:** Unlocks color pickers for **Bar Background**, **Text Color**, **Icon Color**, and **Outline Color** (all support transparency).
- **Outline Width**
  - **Off**, **Thin**, **Medium**, or **Thick** (applied when **Save Status** is set to **Custom**).

Notes:

- The theme changes how the game-page bars look, not how saves work. Warning/error states and the separate game-launch strip keep their distinct appearance.
- When SDH-Ludusavi updates its theme files, it asks CSS Loader to reload automatically. If the theme does not show up right after your first install, choose **Refresh** in CSS Loader.
- On game pages without a save-status bar, the theme reserves a matching blank row below the Play controls so Play controls and Activity stay aligned across games. With **Clean Gameview** enabled, hero artwork extends smoothly behind the status area without shifting your Play controls.

</details>

## Updates and troubleshooting

Open **Updates** in SDH-Ludusavi to **Check now** or enable **Automatically check for updates**. Stable releases are selected by default; **Receive development releases** is optional for testing prereleases and may contain bugs. If you installed a development build or a pull-request test build, you can switch back to a stable release from **Updates** (Decky asks you to confirm before installing).

<details>
<summary><strong>Troubleshooting common problems</strong></summary>

- **A game is missing from Select Game or shows `Not tracked`:** Open **Ludusavi → Launch** to confirm Ludusavi recognizes the game (or add a custom game entry there), then select **Refresh Games** in SDH-Ludusavi.
- **Backups synced from another device still show `Needs first backup` in the menu:** Select **Refresh Games** under **GLOBAL**. External sync tools like Syncthing update backup files without changing Ludusavi's local config timestamps, though automatic launch checks always inspect the current backup files before starting a game.
- **Ludusavi could not start:** If the included Ludusavi executable fails to run, SDH-Ludusavi automatically falls back to the Ludusavi Flatpak if it is installed (available from Discover in Desktop Mode). Check **Logs → View Logs** if neither copy starts.
- **Backup stops and logs mention `mapping.yaml`:** If a game's backup history file (`mapping.yaml` inside that game's backup folder) is missing or damaged, Ludusavi stops backing up that game so it does not overwrite existing backups. Restore `mapping.yaml` if you have a copy, or move that game's subfolder out of your backup folder to a safe place and run **Force Backup** to start fresh. Never delete your backup folder.
- **A game page or HLTB row looks stale right after an in-place plugin update:** Press **B** to return to Home or your Library, then open that game's page again. You do not need to launch a game or restart Steam.
- **The plugin does not appear or an in-plugin update fails:** Restart Decky or Steam, or update manually using the Desktop installer or a GitHub Release ZIP from the **Install** section above. Never delete your Ludusavi backup folder to troubleshoot the plugin.
- **Reporting a problem:** Open **Logs → View Logs** and **View Ludusavi Logs** (you can temporarily turn on **Debug Logging** while reproducing an issue) and open a report on [GitHub Issues](https://github.com/beallio/SDH-Ludusavi/issues) with the versions listed under **Versions**.

</details>

## License

Project-authored code is licensed under the MIT License. Retained portions from `decky-ludusavi` and the Decky plugin template use the BSD-3-Clause license, and bundled components keep their respective licenses. See [LICENSE](LICENSE) and [NOTICE.md](NOTICE.md) for details.

Technical documentation, build steps, and architecture notes are in [DEVELOPMENT.md](DEVELOPMENT.md).
