<p align="center">
  <img src="docs/img/banner-1280x480.png" alt="Sortwyn: find any file, tidy every folder" />
</p>

<h1 align="center">Sortwyn</h1>

<p align="center"><b>Find any file on Windows instantly — and keep Downloads, your Desktop and any drive tidy, with every move undoable.</b></p>

<p align="center">Free and open source · Windows 10/11 · by XniperBuilds</p>

<p align="center"><a href="../../releases/latest"><b>Download for Windows</b></a></p>

---

## What it does

- **Instant search of every file** — reads the NTFS file table directly, so a whole drive (1.4 million files) is searchable after about 15 seconds and stays current as files change. Filters: `ext:pdf`, `size:>1gb`, `dm:lastweek`, `path:downloads`, `"exact phrase"`, `a | b`, `!word`.
- **Search inside documents** — the words in PDFs (scanned ones too, with Windows' own OCR), Word, Excel, PowerPoint and text files. Search `northwind` and an invoice named `1.pdf` that mentions Northwind is found.
- **Quick Search from any app** — one hotkey opens a small search box over whatever you are doing. Pick your own keys.
- **Organize with Undo** — suggests a home for each file (invoices, screenshots, WhatsApp media, movies, seasons, music, installers …); nothing moves until you say so. Every move is listed in the Timeline with Undo, and a file you put back is never moved again.
- **Auto organize** — keeps Downloads and your Desktop tidy on its own, into one `Sortwyn` folder inside each, after a wait you choose. Mixed folders get their own sub-folders. Projects, apps, websites and folders you pick are never touched.
- **Drives** — plug in a messy USB and Sortwyn offers to sort it: the way you keep things on your own PC ("Like my PC"), or its own layout, into a `Sortwyn` folder or straight into the drive. The drive keeps its own history, so you can undo on any PC.
- **Library** — every HTML page on your PC in one place with its title, plus PDFs, videos, music, fonts, apps and scripts; favourites and your own folders.
- **Notes** — logins, cards, Wi-Fi, licences, checklists, copy boards and temporary notes, locked with your Windows account. Attach a note to any file.
- **Duplicates & look-alike photos** — exact copies (byte for byte) and the same photo resized or re-sent; extra copies go to the Recycle Bin after a fresh check.
- **Free space** — a disk map of what fills a drive, and a safe clean-up of old installers, unfinished downloads and temp files.
- **Folder views & right-click** — Explorer shows photo folders as large icons and documents newest first; right-click any folder for *Organize*, *Search here* or *Find duplicates here*.

Everything stays on your PC. Sortwyn sends nothing anywhere.

## Screenshots

**Search** — names, folders and the words inside documents, as you type.
![Search](docs/img/shot-search-1600x1040.png)

**Organize** — every file gets a suggested folder; you choose, then Undo anytime.
![Organize](docs/img/shot-organize-1600x1040.png)

**Drives** — plug in a USB drive and Sortwyn asks how to sort it.
![Drive plugged in](docs/img/shot-drive-1600x1040.png)

**Duplicates** — exact copies across drives; extra copies go to the Recycle Bin.
![Duplicates](docs/img/shot-dupes-1600x1040.png)

## Install

Download `Sortwyn-Setup-<version>.exe` from [Releases](../../releases) and run it. Keep **Instant search of whole drives** ticked to install the read-only **Sortwyn Index** service; without it, Sortwyn searches your own folders only.

The first start shows a short tour and asks once whether to organize Downloads and Desktop automatically. The guide is in the Start menu (**Sortwyn Guide**) and in *Settings → Help*.

## Safety

- Moves never overwrite: a taken name becomes `name (2).ext`. Same drive = rename; another drive = copy, compare byte for byte, then remove the original.
- Every move is journalled before it happens and can be undone (per file, per batch); an interrupted move is settled on the next start.
- Never touched: Windows and program folders, hidden and system files, shortcuts, files open in another program or changed in the last 10 minutes, online-only cloud files (never downloaded), project / app / website folders and anything on your *Never touch* list.
- The index service runs as LocalSystem only to read file tables; it never changes files, and each user only sees results for folders they can open.

## Build from source

Requirements: Rust (stable), Node.js 20+, Windows 10/11 SDK.

```powershell
cd apps\desktop
npm install
npx tauri build --no-bundle          # the app
cd ..\..
cargo build --release -p sortwyn-service -p sortwyn-cli
# installer (Inno Setup 6)
ISCC.exe installer\sortwyn.iss
```

Tests: `cargo test --workspace` (file-moving tests use a folder from `SORTWYN_TEST_LAB`, default `%USERPROFILE%\SortwynTestLab`). The move-safety grid in `qa/casegrid` runs the CLI through 51 combinations of file states and checks that nothing is ever lost or overwritten.

### Layout

| Path | What |
|---|---|
| `crates/sortwyn-index` | MFT reader, USN journal, index, query language |
| `crates/sortwyn-service` | the Sortwyn Index service (named pipe) |
| `crates/sortwyn-content` | text inside documents, OCR, look-alike photos |
| `crates/sortwyn-organize` | classify, protect, mover, journal, auto, drives, duplicates |
| `crates/sortwyn-cli` | `sortwyn.exe` command line |
| `apps/desktop` | the Tauri app |
| `installer` | Inno Setup script and the user guide |

## Connect with us

- WhatsApp channel: https://whatsapp.com/channel/0029VaCwtj965yDBAu7ws320
- Telegram: https://t.me/vexorbuilds

## Licence

GPL-3.0-or-later — see [LICENSE](LICENSE).
