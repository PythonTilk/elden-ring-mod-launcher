# Elden Ring Mod Launcher

Start Elden Ring with your mods, and match your setup to a friend's with one key.

You point the launcher at the folder where you keep your mods. Your friend sends
you a session key. The launcher then loads the same mods in the same order, copies
their co-op settings and password, and tells you exactly what is still missing.

## Set up

1. Install [me3](https://github.com/garyttierney/me3/releases/latest). It loads the
   mods into the game. You can skip it if you only use Seamless Co-op.
2. Download your mods from Nexus into one folder, for example `C:\Mods`. ZIP files
   are fine. The launcher unpacks them.
   - [Seamless Co-op](https://www.nexusmods.com/eldenring/mods/510)
   - [Item and Enemy Randomizer](https://www.nexusmods.com/eldenring/mods/428)
3. Start the launcher and choose that folder.

## Play together

**Host:** if you use the randomizer, open it and randomize once. Then click
**Create key** and send the key to your friends. It contains your co-op password,
so send it only to them.

**Friends:** paste the key and click **Use key**. If the run is randomized, there is
one step the launcher cannot do for you, because the randomizer has its own window:

1. Click **Open randomizer**.
2. Choose **Import options** and pick `session.randomizeopt`.
3. Click **Randomize**.

When the ring closes, click **Play**. In the game, the host uses the Tiny Great Pot
and friends use the Effigy of Malenia.

## If the game crashes

The launcher notices when the game crashes or closes soon after its start. It looks
in the logs and in the crash records of Windows and says what it found. Try these in
order:

1. Update me3, Seamless Co-op and the randomizer. After a game update, randomize
   again.
2. Turn all mods off but one under **Mods** and start again, to find the one that
   crashes.
3. Click **Try compatibility mode**, or turn it on under **Settings**. It only
   exists for starts with me3.
4. Click **Copy report** and ask for help with it. It has versions, mods and logs,
   but no password.

The logs are in these folders. **Open logs** opens the first one.

- `%LOCALAPPDATA%\elden-ring-mod-launcher\data`: `last-start.log` and `report.txt`
- `%LOCALAPPDATA%\garyttierney\me3\data\logs\session`: the log of me3

If the launcher says that `ersc.dll` is missing, your antivirus has probably removed
it. Look in Windows Security under Protection history.

## How the game is started

- **Only Seamless Co-op is on:** its own `ersc_launcher.exe` starts the game, as its
  author recommends. The launcher first copies `ersc_launcher.exe` and the
  `SeamlessCoop` folder from your mod folder into the game folder. What was there
  before is kept in `%LOCALAPPDATA%\elden-ring-mod-launcher\data\game-folder-before`.
  Keep `ersc_launcher.exe` next to the `SeamlessCoop` folder, or me3 is used.
- **More mods are on:** me3 starts the game and loads all of them, with `ersc.dll`
  for Seamless Co-op. Nothing is copied into the game folder.

## Good to know

- A key contains settings and fingerprints of the mods, not the mods themselves.
  Everyone downloads their own copy.
- Mods that only change looks or sounds stay yours alone. You can change that for
  each mod in the list.
- Your saves are backed up before every modded start. The last 10 backups are in
  `%LOCALAPPDATA%\elden-ring-mod-launcher\data\save-backups`.
- Modded games do not connect to the official servers. Without Seamless Co-op, a
  modded game uses its own save, `ER0000-modded.sl2`.
- **Play without mods** starts the normal game through Steam.

## Build it yourself

You need [Rust](https://rustup.rs).

```sh
cargo test
cargo build --release
```

The program is then at `target/release/elden-ring-mod-launcher.exe`.

| File | What it does |
| --- | --- |
| `src/mods.rs` | Finds and identifies mods in the folder |
| `src/key.rs` | Turns a setup into a key and back |
| `src/session.rs` | Compares a setup with a key and applies it |
| `src/randomizer.rs` | Reads the randomizer's runs and options |
| `src/ini.rs` | Edits the Seamless Co-op settings |
| `src/game.rs` | Finds and starts the game, backs up saves |
| `src/own_start.rs` | Starts the game with Seamless Co-op's own launcher |
| `src/crash.rs` | Reads crash records of Windows and build dates |
| `src/report.rs` | Explains failed starts and writes the report |
| `src/launcher.rs` | State and background work |
| `src/app.rs`, `src/scene.rs`, `src/theme.rs` | The window |
| `tools/paint_scene.py` | Paints the background |

The fonts are Alegreya and Alegreya Sans, under the SIL Open Font License.
