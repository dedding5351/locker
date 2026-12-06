<div align="center">

<img src="docs/assets/logo.svg" alt="Locker Logo" width="96" height="96" />

# Locker

**Your academic archive, finally yours.**

A lightweight, local-first desktop workspace that archives your Canvas courses, linked readings, and Gradescope submissions into plain Markdown, PDFs, and searchable local files — before graduation wipes them away.

[![MIT License](https://img.shields.io/badge/License-MIT-3B5BDB.svg)](./LICENSE)
[![Latest Release](https://img.shields.io/github/v/release/dedding5351/locker?include_prereleases&color=3B5BDB)](https://github.com/dedding5351/locker/releases)
[![CI](https://github.com/dedding5351/locker/actions/workflows/ci.yml/badge.svg)](https://github.com/dedding5351/locker/actions/workflows/ci.yml)
[![Tauri v2 + Rust](https://img.shields.io/badge/Tauri%20v2-Rust%20%2B%20React%2019-24C8DB.svg)](https://v2.tauri.app/)
[![Platforms](https://img.shields.io/badge/Platforms-macOS%20%7C%20Windows%20%7C%20Linux-555555.svg)](#download--install)

[Download](#download--install) · [Updating](#updating-locker) · [Try Demo Mode](#try-demo-mode-in-10-seconds) · [Features](#feature-highlights) · [Canvas Setup](#connect-canvas) · [Gemini Notebook](#export-to-gemini-notebook) · [Security](#architecture--security-model) · [Contributing](#documentation--contributing)

<br />

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/hero-dashboard-dark.png" />
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/hero-dashboard-light.png" />
  <img alt="Locker Home Dashboard — Your Vault with Active Courses and Past Courses Ledger" src="docs/assets/hero-dashboard-light.png" width="100%" />
</picture>

</div>

---

## Why Locker?

- **Keep what you earned after graduation:** University LMS portals revoke access after you graduate, transfer, or switch institutions. Locker builds a permanent, offline copy of your courses, lecture slides, notes, linked readings, and graded coursework on your own machine.
- **Strictly read-only, zero IT friction:** No institutional developer keys or brittle one-off scraper scripts. Sign in through your school's normal SSO/MFA flow (Duo, Okta, Shibboleth, Entra ID, Google) or a Canvas Personal Access Token; Locker issues only `GET` and `HEAD` requests and never modifies your courses or grades.
- **Zero lock-in, calm study workspace:** Everything is stored as human-readable Markdown with YAML frontmatter alongside original PDFs and source files — organized by customizable folder templates you can reorganize live without re-downloading.

---

## Feature Highlights

### Calm Study Workspace & Inline Readers

Browse active courses as calm **Active Course Folios** and concluded semesters in a compact **Past Courses Ledger** with normalized term labels. Inside each **Course Hub**, read lectures, assignments, pages, and referenced readings side by side in the Split Inspector — with inline **PDF.js** rendering, **Clean Reader / Original HTML** toggling, syntax-highlighted code, CSV/TSV tables, Jupyter `.ipynb` notebooks, and media viewers across Light (*Gallery Paper*), Dark (*Midnight Library*), and System themes with 4 accent palettes (*Cobalt Ink*, *Iris Violet*, *Botanical Pine*, *Graphite Ink*).

<p align="center">
  <img src="docs/assets/course-hub-reader-split.png" alt="Course Hub with inline PDF.js Split Inspector and Referenced Readings Tray" width="100%" />
</p>

### Side-by-Side My Work Portfolio

Review your coursework with **Assignment Prompt** on the left and **Your Submission, Rubric Breakdown & Instructor Feedback** on the right — unifying Canvas submissions and archived Gradescope graded PDFs, rubrics, regrades, and autograder outputs in one portfolio.

<p align="center">
  <img src="docs/assets/my-work-split.png" alt="My Work Portfolio split view showing assignment prompt alongside graded submission and rubric" width="100%" />
</p>

### Instant Full-Text Search (`⌘K` / `Ctrl+K`)

Powered by embedded **SQLite FTS5**, Locker indexes PDFs, Word `.docx`, PowerPoint `.pptx`, Markdown, HTML pages, source code, Jupyter `.ipynb` notebooks, discussions, and your own submissions locally for millisecond search with highlighted snippets.

<p align="center">
  <img src="docs/assets/command-palette-search.png" alt="Command Palette instant full-text search across PDFs, pages, and submissions" width="100%" />
</p>

<p align="center">
  <img src="docs/assets/demo-search-and-read.gif" alt="Demo of instant full-text search, inline PDF viewing, Clean Reader toggle, and harvested readings" width="100%" />
</p>

### Portable Local Vault (Zero Lock-In)

Your vault is a normal folder on disk (`~/Documents/Locker` by default). Choose a folder preset (`{term}/{course_code} - {course_name}/{category}`, `{course_code} - {course_name}/{module}`, flat, or custom templates with `{institution}` for multiple schools), preview the live directory tree, and reorganize your entire archive atomically without re-downloading. Reveal any item directly in your OS file manager (Finder / File Explorer / File Manager).

<p align="center">
  <img src="docs/assets/vault-organizer.png" alt="Settings Vault and Layout presets with live interactive folder tree preview" width="100%" />
</p>

### Zero-IT Multi-Account Canvas Login

Connect one or multiple university Canvas accounts side-by-side via isolated incognito WebView SSO/MFA or a Personal Access Token (PAT). Every account's credentials are envelope-encrypted locally and isolated per institution.

<p align="center">
  <img src="docs/assets/onboarding-sso.png" alt="Onboarding Connect Canvas screen with School SSO, Access Token fallback, and Explore Demo Vault" width="100%" />
</p>

### Strictly Read-Only Archival, 2-Hop Deep Harvesting, Gradescope & Auto-Sync

- **Hidden Files-Tab Recovery:** Even when an instructor hides Canvas's Files tab (`HTTP 403`), Locker recovers accessible files embedded in syllabi, modules, pages, assignments, and announcements.
- **4-Tier + Bounded 2-Hop Deep Link Harvester:** Archives linked external PDFs/arXiv papers, follows bounded same-host/same-prefix course-website table-of-contents pages (up to 50 linked PDFs/slides), extracts public web articles into Clean Reader Markdown + offline images, and preserves paywalled/login-gated/streaming URLs as honest Tier 4 bookmarks (never bypassing paywalls or DRM) with optional local file attachment.
- **Read-Only Gradescope Connector:** Sign in via isolated WebView SSO with polite `450–700 ms` request spacing to archive original & graded annotated PDFs, rubrics, regrades, and programming autograder outputs alongside matched Canvas courses.
- **Background Auto-Sync & Course Discovery:** Schedule incremental active-term refreshes (`On launch`, `6h`, `12h`, or `Daily`) with per-course policies (`auto`, `always`, `manual`) and automatic new-course notifications — without re-crawling concluded past semesters.

<p align="center">
  <img src="docs/assets/sync-center-gradescope.png" alt="Sync Center and Gradescope integration with background auto-sync and resilient 403 recovery" width="100%" />
</p>

### Export to Gemini Notebook

Package any course or selection of modules into clean, citation-friendly study sources using Locker's pure-Rust **3-tier Smart Bundler** and **5-bucket content recipe** (*Course materials*, *Assignments & rubrics*, *Class Q&A*, *My work*, *Code & notebooks*), automatically optimizing to your Gemini plan cap (`Free: 50`, `Plus: 100`, `Pro: 300`, `Ultra: 500`) via module PDF merging or balanced 2-notebook splits:

- **Local Notebook Pack (Zero Auth — Works Everywhere):** Generates a flat drag-and-drop folder (`README-UPLOAD.txt` + study files) that works immediately on every build and school `.edu` / Google Workspace account.
- **Direct Google Upload (Personal `@gmail.com`):** 1-click Google Desktop OAuth 2.0 + PKCE upload, SHA-256 incremental append, scope expansion, and remote rename (plus Bring-Your-Own Google Cloud OAuth client support in Settings).

<p align="center">
  <img src="docs/assets/gemini-notebook-modal.png" alt="Export to Gemini Notebook modal with scope pills, 5-bucket recipe, plan cap meter, Direct Upload and Local Pack" width="100%" />
</p>

<details>
<summary>Optional Launch Animatic preview (skippable &amp; toggleable in Settings)</summary>
<br />
<p align="center">
  <img src="docs/assets/launch-animatic.gif" alt="Locker Launch Animatic opening smoothly into the workspace" width="100%" />
</p>
</details>

---

## Installation & Quick Start

### Download & Install

#### macOS (Recommended — 1-line install, zero Gatekeeper popups)

Open **Terminal** (`⌘ Space` → type `Terminal` → press `Return`) and paste:

```sh
curl -fsSL https://locker-study.vercel.app/install.sh | sh
```

*(Mirrored on every GitHub Release as `install.sh` and inspectable in [`site/install.sh`](./site/install.sh).)*

What it does:
- Detects Apple Silicon (`arm64`, even inside Rosetta shells) or Intel (`x86_64`) automatically.
- Downloads the latest release from GitHub Releases and verifies its SHA-256 digest against `SHA256SUMS.txt`.
- Installs `Locker.app` into `/Applications` (or `~/Applications` if your Mac account is non-admin — no `sudo` required) and opens Locker immediately with **zero macOS Gatekeeper dialogs**.

#### Direct Installers (Windows, Linux, and macOS `.dmg` fallback)

Prefer not to use Terminal on macOS, or installing on Windows or Linux? Download the latest installer from [GitHub Releases](https://github.com/dedding5351/locker/releases) and optionally verify integrity against `SHA256SUMS.txt`:

| Platform | Architecture | Installer Format |
| :--- | :--- | :--- |
| **macOS** | Apple Silicon (`aarch64`) & Intel (`x86_64`) | `curl \| sh` (recommended) · `.dmg` fallback |
| **Windows** | `x86_64` (Windows 10 / 11) | `.exe` (NSIS) · `.msi` |
| **Linux** | `x86_64` | `.AppImage` · `.deb` · `.rpm` |

> **First-launch notes for direct downloads (unsigned binaries):**
> - **macOS (`.dmg` fallback only):** Releases are ad-hoc signed rather than Apple-notarized, so browser-downloaded `.dmg` installers require a one-time approval in System Settings. Drag `Locker.app` into `/Applications` and open it once — when macOS shows *"“Locker” Not Opened"*, click **Done** (not *Move to Trash*), then open **System Settings → Privacy & Security**, scroll to **Security**, click **Open Anyway** next to Locker, and click **Open Anyway** again to confirm. *(Future updates install inside Locker in 1 click without Gatekeeper popups — see [Updating Locker](#updating-locker).)*
> - **Windows (SmartScreen):** If Microsoft Defender SmartScreen shows *"Windows protected your PC"*, click **More info** → **Run anyway**.
> - **Linux:** Make sure a FreeDesktop Secret Service daemon (`gnome-keyring` or `kwallet`) is running and unlocked for encrypted credential storage.

### Try Demo Mode in 10 Seconds

Want to explore Locker before connecting your school account?

1. **Inside the app:** Click **Explore Demo Vault** on the welcome screen to load the offline **Pacific Tech University** sample vault (`CS 101`, `PHIL 204`, `MATH 240`) with formatted local PDFs, Gradescope submissions, CSV data, a study notebook, and full FTS5 search.
2. **From the command line (isolated vault):**
   ```bash
   LOCKER_DEMO=1 LOCKER_VAULT_ROOT=/tmp/locker-demo pnpm tauri dev
   # or pass --demo to a built binary
   ```
3. **Browser-only UI preview (no Rust build needed):**
   ```bash
   pnpm install && pnpm dev
   ```

### Connect Canvas

- **Recommended — Sign in with School (SSO):** Enter your university's Canvas domain (e.g., `canvas.your-university.edu` or `school.instructure.com`) → click **Open School Login** → sign in through your campus SSO/MFA flow (Duo, Okta, Shibboleth, Entra ID, Google) inside Locker's isolated login window.
- **Alternative — Personal Access Token (PAT):**
  1. Sign in to Canvas in your browser and open **Account → Settings → Approved Integrations → + New Access Token**.
  2. Set a purpose (e.g., `Locker Desktop`) and optional expiry, then click **Generate Token**.
  3. Switch to the **Access Token (PAT)** tab in Locker, enter your Canvas domain, and paste the token.
  *(Some institutions disable student PAT creation; if you don't see `+ New Access Token`, use **Sign in with School (SSO)**.)*

For multi-account setup, Gradescope SSO, and troubleshooting, see [docs/setup-canvas-and-gradescope.md](./docs/setup-canvas-and-gradescope.md).

### Build from Source

#### Common Prerequisites

- **Node.js** `22+` and **pnpm** `10+`
- **Rust** stable toolchain (`1.90+`, via [rustup](https://rustup.rs/))

#### macOS

```bash
xcode-select --install
```

#### Windows

Install **Visual Studio Build Tools** with the **Desktop development with C++** workload (MSVC + Windows 10/11 SDK). The **Microsoft Edge WebView2 Runtime** is preinstalled on Windows 11 (and available from Microsoft for Windows 10).

#### Linux (Ubuntu, Debian, Fedora, Arch)

Install Tauri v2 WebKitGTK build libraries, `libdbus-1-dev` (required by `keyring`'s `sync-secret-service` backend), and a FreeDesktop Secret Service daemon (`gnome-keyring` or `kwallet`):

<details open>
<summary><strong>Ubuntu / Debian</strong></summary>

```bash
sudo apt-get update && sudo apt-get install -y \
  build-essential pkg-config libssl-dev libdbus-1-dev \
  libgtk-3-dev libwebkit2gtk-4.1-dev libayatana-appindicator3-dev \
  librsvg2-dev patchelf gnome-keyring
```

</details>

<details>
<summary><strong>Fedora</strong></summary>

```bash
sudo dnf install -y \
  @development-tools pkgconf-pkg-config openssl-devel dbus-devel \
  gtk3-devel webkit2gtk4.1-devel libayatana-appindicator-gtk3-devel \
  librsvg2-devel patchelf gnome-keyring
```

</details>

<details>
<summary><strong>Arch Linux</strong></summary>

```bash
sudo pacman -S --needed \
  base-devel pkgconf openssl dbus \
  gtk3 webkit2gtk-4.1 libayatana-appindicator \
  librsvg patchelf gnome-keyring
```

</details>

#### Run & Build

```bash
git clone https://github.com/dedding5351/locker.git
cd locker
pnpm install

# Run desktop app in development mode
pnpm tauri dev

# Build an optimized release installer for your OS
pnpm tauri build
```

> **Credential store note for source developers:** Release builds (`pnpm tauri build` and downloaded installers) **always** protect the encryption master key with your native OS credential store (`io.github.dedding5351.locker`). Local debug builds (`pnpm tauri dev`) default to an isolated owner-only file (`dev-master.key` + `credentials.dev.enc` in the OS app-data directory) to avoid repeated macOS Keychain prompts on every recompile; run `LOCKER_USE_OS_KEYCHAIN=1 pnpm tauri dev` to test directly against your OS credential store.

---

## Updating Locker

Locker checks for new releases gently and never installs anything behind your back:

- **Automatic checks (optional):** By default, Locker checks GitHub Releases at most **once every 24 hours** via a static release manifest (`latest.json`) with zero analytics, device IDs, or vault metadata sent. You can turn automatic checks off or trigger a manual check anytime in **Settings → About & Updates**.
- **You stay in control:** When a new release is available, Locker lets you **View Update**, **Remind me later** (snooze for 7 days), or **Skip this version**. Updates **only** download and install when you explicitly click **Install Update & Restart**.
- **1-click Ed25519-verified in-app updates:** On macOS (Apple Silicon & Intel), Windows, and Linux AppImage, clicking **Install Update & Restart** fetches the release directly in Rust, verifies its **Ed25519 signature** against Locker's embedded public key (`updater.json`), atomically replaces the app, and restarts cleanly.
- **No recurring Gatekeeper popups on macOS:** Because Rust downloads the update directly (not through a browser), macOS does not attach a `com.apple.quarantine` flag, so updated builds relaunch without Gatekeeper warnings.
- **Your archive stays untouched:** Updating only replaces the Locker app binary. Your local vault folder (`~/Documents/Locker` or your custom location), `.locker/locker.db` search index, Markdown notes, PDFs, and encrypted credentials remain intact across updates.

### Expected One-Time macOS Keychain Prompt After Updating

On the first launch after updating an ad-hoc signed macOS build (whether via the 1-click in-app updater, `install.sh`, or `.dmg`), macOS will display:

> *"Locker wants to use your confidential information stored in `io.github.dedding5351.locker` in your keychain."*

Click **Always Allow** (and enter your Mac login password if asked). Because ad-hoc signed builds change their binary hash on each release, macOS Keychain asks once to confirm that the updated app can read your existing master key.

### Manual Update Steps (Fallback & Linux Packages)

If you use a Linux `.deb`/`.rpm` package, an older Locker build, or prefer to update manually from [GitHub Releases](https://github.com/dedding5351/locker/releases):

#### macOS

- **Fastest (zero Gatekeeper popups):** Re-run `curl -fsSL https://locker-study.vercel.app/install.sh | sh` — it cleanly quits Locker, verifies `SHA256SUMS.txt`, and swaps `/Applications/Locker.app`.
- **Direct `.dmg`:**
  1. Quit Locker (`⌘Q`) and open the downloaded `.dmg` (`aarch64` for Apple Silicon Macs, `x64` for Intel Macs).
  2. Drag `Locker.app` into `/Applications` and choose **Replace**.
  3. **Gatekeeper:** Double-click **Locker** in `/Applications`. When macOS shows *"“Locker” Not Opened"*, click **Done** (not *Move to Trash*), then open **System Settings → Privacy & Security**, scroll to **Security**, click **Open Anyway** next to Locker, and confirm **Open Anyway**. *(Optional Terminal shortcut: `xattr -cr /Applications/Locker.app`.)*

#### Windows

1. Quit Locker and run the downloaded `.exe` (NSIS) or `.msi` installer to upgrade in place.
2. **SmartScreen:** If Microsoft Defender SmartScreen shows *"Windows protected your PC"*, click **More info** → **Run anyway**.

#### Linux

- **AppImage:** In-app updates work automatically when launched as an AppImage; to update manually, replace your previous `.AppImage` and run:
  ```bash
  chmod +x Locker_*_amd64.AppImage
  ```
- **Debian / Ubuntu (`.deb`):**
  ```bash
  sudo apt install ./Locker_*_amd64.deb
  ```
- **Fedora / RPM (`.rpm`):**
  ```bash
  sudo dnf upgrade ./Locker-*.x86_64.rpm
  ```

#### Optional: Verify Download Integrity (`SHA256SUMS.txt`)

Every GitHub Release includes `SHA256SUMS.txt` (and Locker's **Update Available** dialog shows the SHA-256 hash for your installer). To verify a downloaded installer locally:

```bash
# macOS
shasum -a 256 Locker_*.dmg

# Linux (with SHA256SUMS.txt in the same folder)
sha256sum -c --ignore-missing SHA256SUMS.txt

# Windows (PowerShell)
Get-FileHash .\Locker_*_x64-setup.exe -Algorithm SHA256
```

---

## Keyboard Shortcuts

| Shortcut (macOS) | Shortcut (Windows / Linux) | Action |
| :--- | :--- | :--- |
| `⌘K` | `Ctrl+K` | Toggle Command Palette & instant FTS5 full-text search |
| `⌘\` | `Ctrl+\` | Toggle Left Navigation Rail |
| `Esc` | `Esc` | Close Command Palette, Sync Drawer, or Split Inspector; skip Launch Animatic |
| `Space` / `Enter` | `Space` / `Enter` | Skip Launch Animatic |
| `←` / `→` | `←` / `→` | Previous / next PDF page (when PDF viewer is focused) or resize Split Inspector (when divider is focused) |
| `↑` / `↓` + `Enter` | `↑` / `↓` + `Enter` | Navigate and open Command Palette search results |

---

## Architecture & Security Model

```mermaid
flowchart LR
    UI["React 19 + TS UI<br/>PDF.js · Readers · Search"] <--> IPC["Tauri v2 IPC &<br/>locker-asset:// Protocol"]
    IPC <--> Core["Rust Core<br/>Read-Only Canvas & Gradescope · 4-Tier+2-Hop Harvester<br/>SQLite FTS5 · Vault Organizer · Gemini Smart Bundler"]
    Core <--> Vault[("Local Portable Vault<br/>.md + PDFs + .locker/locker.db")]
    Core <--> Crypto[("XChaCha20-Poly1305<br/>credentials.enc + OS Keychain")]
```

- **Envelope-encrypted credentials:** Session cookies, PATs, and OAuth tokens are stored outside your vault and SQLite database in `credentials.enc` (`XChaCha20-Poly1305` AEAD, `0600` atomic writes, `zeroize` memory scrubbing), sealed with a 32-byte master key in your OS credential store (`io.github.dedding5351.locker`).
- **Strictly read-only institutional clients:** `CanvasClient` and `GradescopeClient` issue only `GET`/`HEAD` requests over `rustls-tls`, strip cookies/auth headers before cross-origin S3 or external redirects, and never attempt to bypass paywalls, CAPTCHAs, or DRM.
- **Hardened local rendering:** `locker-asset://localhost` (macOS/Linux) and `http://locker-asset.localhost` (Windows) restrict access to the `"main"` WebView, block `.locker/locker.db*` and `.locker/tmp/*`, sandbox HTML/SVG snapshots (`ammonia` + `Content-Security-Policy: sandbox`), disable `pdf.js` `eval`, guard executable file launches, and cap Office XML ZIP decompression.
- **Zero telemetry & Ed25519-verified updates:** Locker sends zero analytics, crash reports, or tracking beacons. Optional release update checks (enabled by default, throttled to at most once every 24 hours, and toggleable in **Settings → About & Updates**) run from the Rust backend over a cookie-less client against GitHub's static `latest.json` manifest — never sending device/vault data and never installing silently. When you explicitly click **Install Update & Restart**, Rust verifies the release's Ed25519 signature via `updater.json` before swapping and restarting.

Read the full details in [docs/architecture.md](./docs/architecture.md) and [SECURITY.md](./SECURITY.md).

---

## FAQ & Troubleshooting

<details>
<summary><strong>A course shows a warning that the Canvas Files tab returned HTTP 403 — did my files still archive?</strong></summary>

Yes. Many professors hide Canvas's **Files** navigation tab from students, which makes `/api/v1/courses/:id/files` return `403`. Locker automatically recovers accessible Canvas files linked from your Syllabus, Modules, Pages, Assignments, Announcements, and Discussions (using embedded Canvas file IDs and `verifier` tokens) and logs a brief note in the Sync Drawer.

</details>

<details>
<summary><strong>My university SSO session expired — will reconnecting re-download everything?</strong></summary>

No. Click **Reconnect** in **Settings → Accounts** to refresh your SSO session cookies. Your local vault, `.locker/locker.db` index, and unchanged files remain untouched, and the next sync resumes incrementally using ETags and cached timestamps.

</details>

<details>
<summary><strong>Why does Gemini Notebook Direct Upload require a personal <code>@gmail.com</code> account?</strong></summary>

Google's preview `notebook.googleapis.com/v1` API currently rejects Google Workspace and institutional `.edu` accounts. For `.edu` accounts — and on any unconfigured source build or fork — **Local Notebook Pack** works 100% offline with zero authentication and produces a flat drag-and-drop folder ready for `notebook.google.com`. Source builders who want Direct Upload on a personal `@gmail.com` account can also configure a Bring-Your-Own Google Cloud Desktop OAuth client in Settings — see [docs/gemini-notebook.md](./docs/gemini-notebook.md).

</details>

<details>
<summary><strong>Where do my vault files, database, and encrypted credentials live?</strong></summary>

- **Portable vault:** `~/Documents/Locker` by default (changeable in **Settings → Vault & Layout** or via `LOCKER_VAULT_ROOT`).
- **SQLite + FTS5 index:** `<vault_root>/.locker/locker.db` (contains course metadata and search index, never credentials).
- **Encrypted credentials:** Inside your OS application data directory (`credentials.enc` in release builds; `credentials.dev.enc` + `dev-master.key` in `pnpm tauri dev` debug builds unless `LOCKER_USE_OS_KEYCHAIN=1` is set).

</details>

<details>
<summary><strong>Linux reports that the Secret Service / keyring is unavailable</strong></summary>

Ensure a FreeDesktop Secret Service provider such as `gnome-keyring` or `kwallet` is installed, running in your desktop session, and unlocked. Minimal window managers (Sway, i3, Hyprland) often need `gnome-keyring-daemon --start --components=secrets` launched at session startup.

</details>

---

## Documentation & Contributing

| Document | Description |
| :--- | :--- |
| [docs/architecture.md](./docs/architecture.md) | Dual-layer vault, `locker-asset` protocol, envelope encryption, harvester & bundler design |
| [docs/setup-canvas-and-gradescope.md](./docs/setup-canvas-and-gradescope.md) | University SSO, Canvas PAT, multi-account setup, Gradescope connector & troubleshooting |
| [docs/gemini-notebook.md](./docs/gemini-notebook.md) | Local Pack vs Direct Google OAuth, 5-bucket Smart Bundler, BYO OAuth & maintainer notes |
| [docs/testing.md](./docs/testing.md) | Offline Axum mock harnesses, Vitest suites, Demo Mode & environment variables |
| [CONTRIBUTING.md](./CONTRIBUTING.md) | Contributor workflow, module map, read-only & zero-PII invariants, CI verification commands |
| [SECURITY.md](./SECURITY.md) | Private vulnerability reporting, redaction rules & security architecture |
| [CODE_OF_CONDUCT.md](./CODE_OF_CONDUCT.md) | Community standards and enforcement |
| [CHANGELOG.md](./CHANGELOG.md) | Release history |
| [THIRD_PARTY_NOTICES.md](./THIRD_PARTY_NOTICES.md) | Open-source font, frontend, and Rust crate license notices |

---

## License

Licensed under the [MIT License](./LICENSE) (`Copyright (c) 2026 Locker Contributors`).

> **Non-Affiliation Notice:** Locker is an independent open-source project and is not affiliated with, endorsed by, or sponsored by Instructure, Turnitin/Gradescope, or Google. All product names, logos, and trademarks belong to their respective owners.
