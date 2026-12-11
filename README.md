# RoAFK

A local-only Roblox account manager and anti-AFK tool for Windows, written in Rust.
Keep your accounts signed in, launch one or all of them into a game, watch the
running clients, and stop Roblox kicking idle ones.

## Features

- **Sign in with Roblox**: no password typed into RoAFK. It shows a short code, you enter
  it on roblox.com and approve. (Pasting a cookie still works under "Advanced".)
- **Encrypted vault**: sessions are encrypted with Windows DPAPI (tied to your Windows user)
  and never stored in plain text. Nothing leaves your PC except requests to roblox.com and the optional update check on GitHub.
- **Accounts**: avatars, username, display name and Robux, alias, search, multi-select,
  validate one or all.
- **Launch anything**: game link, place ID or private-server link, optional job ID. Accounts
  launch one after another with a cooldown.
- **Same server by default**: a batch is put in one public server with room for everyone, and
  later launches join the server your running clients are already in. Turn it off any time.
- **Server browser**: list public servers (players, ping) and pick one.
- **Live previews**: the Instances page shows each client's window live, three tiles per row,
  with CPU, memory, uptime, and Show / Minimize / Close per client. Windows draws the previews
  itself, so they cost almost no CPU and never make the Roblox windows flash. Every preview box is
  the same size; squarer windows get black bars at the sides.
- **Window management**: Tile, Stack, Minimize all, Restore all, or tile automatically
  after launching. "Close all" is click-and-hold, with a pill that charges up while you hold.
- **Auto-rejoin**: a client launched by RoAFK that closes or crashes is relaunched (max 3 times
  per 10 minutes per account); falls back to any public server if the old one is gone.
- **Anti-AFK**: while you're away from the PC, each client is briefly brought to the front and
  gets an F13 tap then Space (the character hops), then focus returns. F8 toggles it anywhere.
- **Session memory**: ticked accounts, the game/server you picked, your last page and your
  settings come back next time. Clients you launched stay linked to their account (and avatar)
  even if you close and reopen RoAFK.
- **Multi-instance**: run several Roblox clients side by side. A tiny hidden helper process
  (RoAFK itself, started with `--lock-keeper`) holds Roblox's single-instance lock,
  so your clients keep running if you close RoAFK. It quits by itself once RoAFK and every client are
  closed. If Roblox was already open before RoAFK first started, launching accounts closes those
  clients once so the helper can take the lock. Nothing is closed just by opening RoAFK.
- **Fine-tune** (saved between sessions): FPS cap, lowest render quality, MSAA, texture quality,
  rendering mode, grey sky, no grass, pause lighting updates, plus a "Lightest graphics" preset.
- **Overlay**: optional always-on-top status pill (F7).
- **Discord rich presence**: shows "Playing RoAFK" with your client count and anti-AFK state on your
  profile (Discord desktop app; toggle in Settings). Only counts are shared, never account names or games.
- **One-piece window**: RoAFK draws its own title bar, which doubles as the tab bar; light mode,
  icons-only tabs, compact list, and subtle page transitions.
- **Accent colours**: Violet, Cyan, Emerald, Amber or Rose, each with a light variant. Pick one in
  Settings → Appearance, where a slider also sets how strongly the primary buttons glow.
- Tray icon, hide-to-tray on close, single instance.

Hotkeys: **F7** overlay, **F8** toggle anti-AFK, **F9** exit.

## Not implemented (yet)

Master password / Windows Hello, per-client CPU and bandwidth limits, Roblox client updater,
encrypted backups, groups and favourites, share-link resolution, Discord webhooks.

## Install

Download `RoAFK.exe` from [Releases](../../releases) and run it. It's a single file.

Needs Windows 10/11 (64-bit). The exe is unsigned, so SmartScreen will warn on first run:
**More info → Run anyway**. See *Antivirus warnings* below if Windows Security quarantines it.

To verify your download, compare its SHA-256 hash with `SHA256.txt` on the same release page.

Your data lives in `%LOCALAPPDATA%\RoAFK`.

## Using it

1. **Accounts → Add account → Sign in with Roblox**. Open the page it shows, enter the code while
   signed in to the account you want to add, and approve.
2. Tick the accounts you want, go to **Launch**, paste a game link or place ID.
3. **Launch selected**. For multi-instance, leave that option on in Settings and
   start RoAFK *before* any Roblox client is running.

## Troubleshooting

**"VCRUNTIME140.dll was not found"** — install <https://aka.ms/vs/17/release/vc_redist.x64.exe>.

**Window doesn't open** — RoAFK needs OpenGL; update your graphics driver.

**A second client won't start** — Multi-instance needs RoAFK to hold Roblox's lock before any
client exists. RoAFK closes already-open clients for you when you launch accounts from it; make sure
Settings → multi-instance is on. If the log says another program holds the lock, close it
(for example another Roblox launcher or multi-instance tool) and restart RoAFK.

**Previews are blank**
Live previews are drawn by Windows itself and float above the page, so a card that is only
partly scrolled into view shows just the visible part of its preview. Minimized windows may show nothing: use Show to restore one.


**Sign-in code doesn't work**
Quick Login must be allowed for the account. If it keeps failing, use Advanced → cookie.

**FPS cap does nothing**
It edits Roblox's ClientAppSettings.json and only applies to clients started afterwards.
Roblox updates can reset or ignore it.

**"cookie is invalid or expired"** — log in to Roblox again and add the account with a fresh cookie.
Logging out of the browser session you copied it from invalidates it.

**Launch does nothing** — Roblox must be installed (it provides the `roblox-player:` handler).

## Build from source

Requires Windows and [Rust](https://rustup.rs) (MSVC toolchain + Visual Studio C++ Build Tools).

    cargo build --release

Output: `target\release\roafk.exe`. Pushing a tag like `v2.0.0` builds a release on GitHub
Actions (see `.github/workflows/release.yml`).

## Updates

RoAFK checks GitHub for a newer release when it starts and every few hours after that. If one
exists, a banner appears. **Update now** downloads the new RoAFK.exe, checks it against the
SHA-256 in the release's `SHA256.txt`, swaps it in and restarts RoAFK. Your accounts and settings
are kept, and running Roblox clients are not touched. **Release page** opens the download page
instead, which is also the fallback if RoAFK can't write to its own folder. Nothing is installed
unless you click. Turn the check off in Settings → App → Check for updates.

## Antivirus warnings

RoAFK is unsigned and does things antivirus heuristics associate with malware, even though it is
local-only and fully open source here: it stores account cookies (encrypted), simulates key presses,
runs a hidden helper process, and can replace its own exe when you click *Update now*. Windows
Defender may therefore flag it as a generic or "machine learning" detection, and every new release
has a new file hash, so it can happen again.

If it happens:
1. **Check it's genuine.** Compare the file's SHA-256 with `SHA256.txt` on the release page, or
   build it yourself (see *Build from source*).
2. In **Windows Security → Virus & threat protection → Protection history**, open the entry and
   choose **Restore** / **Allow on device**. Only do this for a file you have verified.
3. Please also report it so it can be fixed for everyone: open an issue with the detection name
   shown in Protection history, and submit the file at
   <https://www.microsoft.com/en-us/wdsi/filesubmission> as a false positive.

## Security notes

Treat your cookie like a password: anyone with it controls the account. RoAFK only
sends it to roblox.com (the update check talks to GitHub and sends no account data). Because DPAPI ties the vault to your Windows user, the saved
accounts can't be decrypted on another PC or user; re-add them there.

## Disclaimer

Independent project, not affiliated with or endorsed by Roblox Corporation. Use it only
with accounts you own. Roblox doesn't officially support running several clients at once
and may change how its client behaves at any time; check Roblox's Terms of Use and the
rules of the experiences you play before using any automation.

## License

[MIT](LICENSE)
