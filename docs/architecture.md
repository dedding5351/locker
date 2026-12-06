# Architecture Overview

Locker is a local-first desktop application built with **Tauri v2 (Rust)** and **React 19 + TypeScript + Tailwind CSS v4**. Every piece of course content lives on disk in an open, human-readable directory structure backed by an embedded SQLite + FTS5 index, while institutional credentials stay isolated in an envelope-encrypted store protected by your operating system's credential manager.

```mermaid
flowchart LR
    UI["React 19 + TypeScript UI<br/>(Zustand, TanStack Query, PDF.js)"]
    IPC["Tauri v2 IPC & Events<br/>(main window only)"]
    Proto["Sandboxed Asset Protocol<br/>locker-asset:// · http://locker-asset.localhost"]

    subgraph Rust["Rust Core (src-tauri)"]
        Auth["Auth & Envelope Crypto<br/>XChaCha20-Poly1305 + OS Keychain"]
        Clients["Read-Only Clients<br/>Canvas & Gradescope (GET/HEAD)"]
        Harvest["4-Tier + 2-Hop Harvester<br/>SSRF Guard + Readability"]
        Sync["Sync Orchestrator &<br/>Auto-Sync Scheduler"]
        Vault["Vault Layout &<br/>Atomic Organizer"]
        DB["SQLite WAL + FTS5<br/>(.locker/locker.db)"]
        Bundler["Gemini Smart Bundler<br/>5-Bucket + lopdf Merge"]
        Updater["Release Checker & Updater<br/>latest.json + Ed25519 updater.json"]
    end

    FS[("Portable Local Vault<br/>Markdown + PDFs + Slides")]
    Keyring[("OS Credential Store<br/>io.github.dedding5351.locker")]
    Ext["External Services<br/>Canvas · Gradescope · Google API · GitHub Releases"]

    UI <--> IPC
    UI --> Proto
    IPC <--> Rust
    Proto --> FS
    Auth <--> Keyring
    Sync --> Clients
    Sync --> Harvest
    Sync --> Vault
    Sync --> DB
    Vault <--> FS
    Bundler --> DB
    Bundler --> FS
    Clients -->|GET / HEAD| Ext
    Harvest -->|GET / HEAD| Ext
    Bundler -->|User-initiated OAuth| Ext
    Updater -->|Optional 24h GET| Ext
```

---

## 1. Dual-Layer Local Vault (Zero Lock-In)

Locker separates **human-owned files** from **rebuildable application metadata** inside your vault directory (defaulting to `~/Documents/Locker`, configurable in Settings or via `LOCKER_VAULT_ROOT`):

### Portable Course Tree

Every synced course is stored as plain files you can open in any editor, file manager, or backup tool:

- **Markdown with YAML frontmatter (`.md`):** Syllabi, Canvas pages, assignment prompts, announcements, discussion threads, rubric summaries, and harvested web articles include normalized metadata (`locker_type`, `canvas_id`, `title`, `author`, `course`, `term`, `source_url`, `reading_time_min`, `synced_at`).
- **Original binary & source files:** PDFs, PowerPoint decks, Word documents, CSV/TSV datasets, Jupyter `.ipynb` notebooks, code archives, and your submitted coursework (including Gradescope original & graded annotated PDFs).
- **Customizable layout presets:** Choose between `term_course_category` (`{term}/{course_code} - {course_name}/{category}`), `course_module` (`{course_code} - {course_name}/{module}`), `term_course_flat` (`{term}/{course_code} - {course_name}`), or a custom template supporting `{institution}`, `{term}`, `{course_code}`, `{course_name}`, `{category}`, and `{module}` tokens.
- **Cross-platform path sanitization:** Path segments strip illegal characters (`/ \ : * ? " < > |` and control characters), prefix Windows reserved device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`, `LPT1`–`LPT9`) with `_`, and cap length to 100 characters while preserving file extensions.
- **Atomic live reorganization:** Changing your vault layout computes a deterministic plan (`plan_reorganize`) and moves files atomically (`execute_reorganize`) while updating SQLite pointers and asset URLs — without re-downloading anything from Canvas.

### Internal Metadata Directory (`.locker/`)

Inside the vault root, `.locker/` holds machine-managed artifacts:

| Path | Purpose |
| :--- | :--- |
| `.locker/locker.db` | Pooled SQLite database (`WAL` mode, foreign keys enabled, `r2d2` pool) storing course catalogs, sync state, Gradescope mappings, Gemini Notebook export deltas, and the **FTS5** full-text search index (extracting text from PDF, DOCX, PPTX, Markdown, HTML, code, `.ipynb`, posts, and submissions). |
| `.locker/blobs/` | Localized images downloaded for offline Tier 3 web articles so reading offline requires zero third-party image requests. |
| `.locker/snapshots/` | `ammonia`-sanitized original HTML snapshots for Clean Reader ↔ Original HTML toggling. |
| `.locker/tmp/` | Temporary staging directory for atomic writes (strictly blocked from the asset protocol). |

> **Privacy note:** `.locker/locker.db` never stores session cookies, PATs, or OAuth tokens, though it does store course metadata and Gradescope/Canvas records. Never attach `.locker/locker.db` to public issues.

---

## 2. Sandboxed Local Asset Protocol

Locker streams local PDFs, images, HTML snapshots, and media to the frontend over a custom Tauri URI scheme with full HTTP `Range` (`206 Partial Content`) support for `pdf.js` and HTML5 media playback:

- **macOS & Linux:** `locker-asset://localhost/<percent-encoded-relative-path>`
- **Windows (WebView2):** `http://locker-asset.localhost/<percent-encoded-relative-path>`

Security boundaries enforced on every request in `src-tauri/src/lib.rs` and `src-tauri/src/vault/protocol.rs`:

1. **Main-WebView isolation:** Requests originating from secondary login WebViews (`canvas-sso-login`, `gradescope-sso-login`) are rejected with `403 Forbidden`.
2. **Canonical path containment:** Raw and percent-decoded segments containing `..`, `.`, null bytes, or OS separators are rejected; resolved paths are verified to remain inside `vault_root`.
3. **Internal DB isolation:** `.locker/locker.db*` and `.locker/tmp/*` are strictly denied. Inside `.locker/`, only `.locker/blobs/` and `.locker/snapshots/` are servable.
4. **Origin-scoped CORS & content hardening:** Responses reflect only matched Tauri app origins (plus `http://localhost:1420` only in debug builds), send `X-Content-Type-Options: nosniff`, apply `Content-Security-Policy: sandbox` to `text/html` and `image/svg+xml`, and serve `.js`/`.mjs` files as `text/plain; charset=utf-8`.

---

## 3. Envelope-Encrypted Credential Storage

Credentials (Canvas SSO cookies, Canvas PATs, Gradescope cookies, Google OAuth refresh/access tokens, and optional BYO OAuth client configs) are never stored in SQLite or inside the user's vault directory.

- **Ciphertext file:** Stored in the OS application data directory (`credentials.enc`), written atomically with `0600` permissions on Unix.
- **AEAD encryption:** Uses **XChaCha20-Poly1305** with random 24-byte nonces and the 5-byte `LCKR\x01` envelope header bound as Associated Data (AAD). Secret buffers are wrapped in `zeroize::Zeroizing` so plaintext key material is scrubbed on drop, and `Debug` implementations redact all secrets.
- **OS Keychain master key:** A single 32-byte master key (`master_key_v1`) is stored in the native OS credential manager under service identifier **`io.github.dedding5351.locker`** via `keyring`:
  - **macOS:** Keychain (`apple-native`)
  - **Windows:** Windows Credential Manager (`windows-native`) — storing only a 32-byte master key avoids Windows's 2,560-byte credential blob ceiling on large university SSO cookie jars.
  - **Linux:** FreeDesktop Secret Service (`sync-secret-service` via D-Bus, e.g. `gnome-keyring` or `kwallet`).
- **Debug vs. release builds:** Release builds (`pnpm tauri build` and GitHub Releases installers) unconditionally use `OsKeyringBackend`. Under `#[cfg(debug_assertions)]` (`pnpm tauri dev`), Locker defaults to an isolated dev backend (`DevFileMasterKeyBackend` using `0600` `dev-master.key` + `credentials.dev.enc`) so ad-hoc recompiled binaries do not trigger repeated macOS Keychain ACL dialogs. Set `LOCKER_USE_OS_KEYCHAIN=1` to exercise the OS credential manager in dev mode.
- **Unsigned macOS release updates:** Until Apple Developer ID signing is enabled, replacing `/Applications/Locker.app` with a newer unsigned release updates the app's ad-hoc code hash, so macOS Keychain prompts once to re-approve access to `io.github.dedding5351.locker` (**Always Allow**).

---

## 4. Read-Only Institutional Sync & 4-Tier + 2-Hop Harvester

### Canvas & Gradescope Clients (`src-tauri/src/canvas/`, `src-tauri/src/connectors/`)

- **Read-only guarantee:** Both `CanvasClient` and `GradescopeClient` issue exclusively `GET` and `HEAD` HTTP requests over `rustls-tls`.
- **Resilient & polite crawling:** `CanvasClient` respects `x-rate-limit-remaining`, `Retry-After`, ETag / `If-Modified-Since` conditional caching, and pagination `Link` headers. `GradescopeClient` enforces sequential human-paced throttling (`450–700 ms` with jitter) and halts cleanly if a Cloudflare anti-bot challenge is encountered.
- **Cross-origin credential stripping:** Before following redirects to external download hosts (such as S3 pre-signed URLs) or external reading links, all institutional `Cookie` and `Authorization` headers are stripped, and external targets are validated against SSRF policies.

### 4-Tier External Link Harvester + 2-Hop Course-Site Pass (`src-tauri/src/harvester/`)

Every link extracted from Canvas syllabi, pages, modules, assignments, announcements, and discussions flows through a deterministic 4-tier classifier:

| Tier | Category | Behavior |
| :--- | :--- | :--- |
| **Tier 1** | Canvas-internal links | Routed back to the Canvas sync engine — including automatic recovery of HTML-embedded Canvas files (with `verifier` tokens) even when a course disables the Files tab (`HTTP 403`). |
| **Tier 2** | External downloadable documents | Downloads public PDFs, Office docs, CSVs, ZIPs, and arXiv papers under SSRF IPv4/IPv6 + DNS-rebinding guards, per-host concurrency caps (`2`), and size limits (`100 MB` default). |
| **Tier 3** | Public readable web articles | Extracts clean article prose via readability into Markdown + `ammonia`-sanitized HTML snapshot + localized images (`5 MiB` per image, `20 MiB` per article). |
| **Tier 4** | Gated, paywalled, streaming, or external tools | Preserves clean metadata bookmarks without bypassing paywalls, login gates, CAPTCHAs, or DRM streams. Users can manually attach a local PDF/file to any bookmarked reading. |

When **Course-site PDF harvesting** is enabled, Locker also performs a **bounded 2-hop pass** on external course-website pages: it scans same-host/same-prefix links (capped at `50` documents per table-of-contents page) to archive linked lecture notes and slide decks without crawling the open web.

### Background Auto-Sync & Course Discovery (`src-tauri/src/sync/scheduler.rs`)

Locker classifies courses by enrollment activity (`ActiveToday`, `Upcoming`, `Archived`) and per-course policy (`auto`, `always`, `manual`). Scheduled background syncs (`On launch`, `Every 6 hours`, `Every 12 hours`, or `Daily`) refresh active courses incrementally without re-crawling concluded past terms, while optionally discovering newly enrolled courses (`Off`, `Notify`, or `AutoAddActive`).

---

## 5. Gemini Notebook Smart Bundler (`src-tauri/src/notebook/`)

Locker's Gemini Notebook integration separates **offline content preparation** from **delivery**:

1. **Inventory & 5-Bucket Recipe (`inventory.rs`, `converters.rs`):** Collects course materials, assignments & rubrics, class Q&A digests, optional personal work (framed with a student-work banner), and optional code/Jupyter notebooks. Office files (`.docx`, `.pptx`, `.xlsx`) are parsed in pure Rust with strict ZIP entry decompression caps.
2. **Deterministic 3-Tier Planner (`planner.rs`, `pdf_merge.rs`):** Fits course materials within the user's selected Gemini plan source cap (`Free: 50`, `Plus: 100`, `Pro: 300`, `Ultra: 500`):
   - *Tier 0:* Optimal standalone citations + module digests.
   - *Tier 1:* Compacted syllabus/module digests + merged small tables (`< 200 KiB`).
   - *Tier 2:* Pure-Rust `lopdf` module PDF merging or balanced **Split into 2 notebooks**.
3. **Dual Delivery (`local_export.rs`, `oauth.rs`, `client.rs`, `manager.rs`):**
   - **Local Notebook Pack:** Atomically writes a flat, drag-and-drop directory with `README-UPLOAD.txt` and SQLite delta tracking — zero auth required.
   - **Direct Google API:** Authenticates via system-browser Google Desktop OAuth 2.0 + PKCE (`S256`) on an ephemeral `127.0.0.1` loopback listener, uploads sources at bounded write pacing (`<= 19.3` writes/min with `429` retry handling), and supports SHA-256 incremental append, scope expansion, and remote `PATCH` rename.

See [docs/gemini-notebook.md](./gemini-notebook.md) for full details.

---

## 6. Optional Release Update Checks & In-App Updates (`src-tauri/src/updater.rs`)

Locker pairs a zero-telemetry release checker with user-initiated, Ed25519-verified 1-click in-app updates designed for campus networks, strict origin isolation, and zero recurring macOS Gatekeeper friction:

- **Dual static manifests + API fallback:** Tagged releases run `.github/scripts/generate-latest-manifest.mjs` in `.github/workflows/release.yml` to publish both a backward-compatible `latest.json` (including optional `updaterUrl`) and Tauri v2's Ed25519 `updater.json` alongside `SHA256SUMS.txt` and `site/install.sh`. The Rust backend queries `https://github.com/dedding5351/locker/releases/latest/download/latest.json` first (avoiding GitHub REST API IP rate limits behind shared campus Wi-Fi NATs) and falls back to `https://api.github.com/repos/dedding5351/locker/releases?per_page=10` when `latest.json` returns `404`.
- **Isolated Rust HTTP client:** Update checks and downloads run inside the Rust backend over `rustls-tls` — never widening the WebView Content Security Policy, never sending institutional credentials, and never transmitting device IDs, vault metadata, or analytics.
- **24-hour throttle & user control:** Automatic checks are enabled by default, throttled to at most once every 24 hours via `vault_settings.last_update_check_at`, and toggleable anytime in **Settings → About & Updates** (with manual checks, 7-day snooze, and per-version skip). Updates are **never** downloaded or installed silently.
- **Ed25519-verified 1-click in-app install (`app_install_update`):** On release builds with a configured minisign public key (`src-tauri/tauri.conf.json`) and a supported target (macOS, Windows, or Linux AppImage), clicking **Install Update & Restart** invokes `app_install_update`:
  1. Validates the target `updater.json` URL strictly against Locker's trusted HTTPS GitHub release allowlist (`github.com/dedding5351/locker/releases/.../updater.json`).
  2. Uses `tauri-plugin-updater` to fetch `updater.json`, download the platform bundle (`.app.tar.gz`, `-setup.exe`, or `.AppImage`), and verify its **Ed25519 minisign signature** against the compile-time public key before swapping binaries.
  3. Streams progress events (`locker://update-progress`) strictly to the `"main"` WebView, runs a best-effort SQLite WAL checkpoint before calling `app.restart()`, and falls back cleanly to opening the verified GitHub Releases download if any error occurs (or on Linux `.deb`/`.rpm` / debug builds).
- **Zero-Gatekeeper macOS delivery:** First installs via `site/install.sh` (`curl | sh`) and subsequent Rust-fetched in-app updates avoid browser `com.apple.quarantine` attributes, so ad-hoc signed `Locker.app` builds launch without Gatekeeper warnings while preserving the expected one-time macOS Keychain confirmation (`io.github.dedding5351.locker` → **Always Allow**) when the ad-hoc binary hash changes between releases.
