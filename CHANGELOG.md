# Changelog

All notable changes to **Locker** will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.4] - 2026-12-05

### Added

- **macOS One-Line `curl | sh` Installer (Zero Gatekeeper Popups):**
  - Added POSIX-compliant [`site/install.sh`](./site/install.sh) hosted at `https://locker-study.vercel.app/install.sh` (with `text/plain` + `X-Content-Type-Options: nosniff` headers in `vercel.json`) and attached to every GitHub Release as `install.sh`.
  - Automatically detects Apple Silicon (`arm64`, including inside Rosetta 2 shells) vs. Intel (`x86_64`), resolves the latest GitHub Release tag without burning API rate limits, verifies the downloaded archive against `SHA256SUMS.txt`, atomically installs `Locker.app` into `/Applications` (or `~/Applications` without `sudo`), and launches Locker with zero `com.apple.quarantine` attributes.
- **Cross-Platform Ed25519 1-Click In-App Updater:**
  - Integrated `tauri-plugin-updater` and `tauri-plugin-process` in `src-tauri/` with Ed25519 signature verification (`bundle.createUpdaterArtifacts: true` and `plugins.updater.pubkey` in `src-tauri/tauri.conf.json`), strict manifest URL allowlisting (`validate_updater_manifest_url`), minisign public key validation, best-effort SQLite `PRAGMA wal_checkpoint(TRUNCATE)` prior to restart, and live `"locker://update-progress"` IPC events strictly scoped to the `"main"` window.
  - Added **Install Update & Restart** progress UI across `UpdateModal`, `UpdateController`, and **Settings → About & Updates**, with live download percentage/byte progress, automatic fallback to manual download/SHA-256 verification for Linux `.deb`/`.rpm` or unsigned builds, and expected one-time macOS Keychain guidance.
- **Signed `updater.json` Release Manifest Pipeline:**
  - Extended `.github/scripts/generate-latest-manifest.mjs` and `.github/workflows/release.yml` to generate and publish Tauri v2's `updater.json` (with per-platform Ed25519 `.sig` signatures for `darwin-aarch64`, `darwin-x86_64`, `windows-x86_64`, and `linux-x86_64`) alongside backward-compatible `latest.json` (`updaterUrl`), `SHA256SUMS.txt`, and `install.sh`.
- **Redesigned Guided macOS Landing Page:**
  - Updated the landing page (`site/index.html`, `site/app.js`, `site/styles.css`, `site/scripts/build.mjs`) with an **Install for Mac** Hero CTA, a calm 3-step **Quick Install** modal and inline `#download` card featuring one-click copy for `curl -fsSL https://locker-study.vercel.app/install.sh | sh`, and an inline **"Prefer not to use Terminal?"** `.dmg` fallback with System Settings approval steps.

## [0.1.3] - 2026-12-04

### Fixed

- **In-App Update Checker Pre-Release Discovery:**
  - Switched primary release discovery in `src-tauri/src/updater.rs` from `/releases/latest` (which excludes GitHub pre-releases and returned HTTP `404` when only pre-releases were published) to `GET /repos/dedding5351/locker/releases?per_page=10`, filtering out drafts and selecting the highest valid SemVer published release.
  - Enriched newer releases with their attached per-release `latest.json` manifest (preserving SHA-256 checksums, platform installers, and changelog notes) while propagating GitHub's `prerelease` status and falling back to GitHub API assets or `/releases/latest/download/latest.json` on missing manifests or API rate limits.
  - Aligned SemVer version comparison (`is_newer_version`) with SemVer 2.0.0 precedence so newer pre-releases are surfaced while downgrades remain ignored.

### Added

- **Pre-Release Badges & Manifest Metadata:**
  - Added `isPrerelease` to `ReleaseInfo`, `latest.json`, `.github/scripts/generate-latest-manifest.mjs`, and `.github/workflows/release.yml`.
  - Displayed a **Pre-release** badge in **Settings → About & Updates** and `UpdateModal`, along with pre-release-aware startup notification copy.

## [0.1.2] - 2026-12-04

### Fixed

- **macOS File-Descriptor Exhaustion & Binary Download Resilience:**
  - Raised the Unix/macOS soft `RLIMIT_NOFILE` limit at startup (safely capped at the OS hard limit), trimmed eager SQLite `r2d2` idle connections (`max_size(8).min_idle(Some(2))`), disabled idle socket pooling (`pool_max_idle_per_host(0)`) on one-shot external CDN download clients (`CanvasClient` and `GradescopeClient`), and capped idle keep-alive pools on Canvas API and harvester clients — eliminating intermittent `EMFILE` (*"Too many open files"*) download failures during large multi-course syncs.
  - Deferred temporary directory/file creation in `download_to_path` until after HTTP response headers succeed so failed requests never hold open file descriptors or touch disk.
  - Added bounded exponential-backoff retries to Canvas file downloads for transient transport, DNS, timeout, and HTTP `502`–`504` errors, and separated DNS resolution errors from SSRF policy blocks.
  - Preserved underlying OS and HTTP error details (`LockerError::display_with_details()`) in download failure messages and logs, and included anchor labels in embedded-file `403`/`404` warnings.
- **Sync Center Warning Triage:**
  - Separated expected informational course-tab fallback notes (such as disabled Pages or restricted Files tabs) from actionable download failures in `SyncDrawer`.
- **PDF & Submission Attachment Failure Preview UI:**
  - Exposed persisted `errorMessage` on `LibraryItem` and `SubmissionCommentAttachmentDto` and wired `downloadStatus`, `errorMessage`, and `courseId` into `PdfReader` across all inspector and inline preview entry points.
  - Replaced the misleading browser/demo `locker-asset://` placeholder shown for undownloaded desktop PDFs with clear **Download failed** / **Not downloaded** / **Skipped** badges, the persisted download error message, and one-click **Retry Course Sync** / **Open Sync Center** actions.
  - Surfaced **Download failed** / **Pending** / **Skipped** badges and inline error summaries on submitted files and instructor comment attachments in `AssignmentSubmissionSplit`.

## [0.1.1] - 2026-12-03

### Added

- **In-App Release Update Checker & Manifest:**
  - Added gentle, privacy-respecting release update checks backed by a static `latest.json` release manifest with SHA-256 checksums, platform-aware installer links, **Settings → About & Updates**, snooze/skip controls, and non-destructive upgrade guidance.

### Fixed

- **macOS Gatekeeper First-Launch Compatibility:**
  - Enabled ad-hoc macOS app bundle signing (`signingIdentity: "-"`) in Tauri so `Locker.app` ships with sealed `Info.plist` metadata and `Contents/_CodeSignature/CodeResources`, fixing macOS Gatekeeper error `-67056` (*"code has no resources but signature indicates they must be present"*).
  - Non-technical macOS users can now open Locker via the standard **Done → System Settings → Privacy & Security → Open Anyway** flow without needing Terminal (`xattr`).
  - Updated macOS first-launch instructions across the landing page, README, GitHub release notes, and in-app update dialog.

## [0.1.0] - 2026-12-02

Initial open-source release of **Locker** — a lightweight, local-first desktop workspace and academic archive built with Tauri v2 (Rust) and React 19 + TypeScript + Tailwind CSS v4.

### Added

- **Zero-IT Multi-Account Canvas Login:**
  - Isolated incognito native WebView SSO login supporting Duo, Okta, Shibboleth, Entra ID, and Google institutional flows without IT admin approval.
  - Canvas Personal Access Token (PAT) fallback authentication.
  - Multi-account management for connecting multiple institutions side-by-side, with `{institution}` vault layout token support.
- **Strictly Read-Only Canvas Sync & 4-Tier + 2-Hop Deep Link Harvester:**
  - `GET`/`HEAD`-only Canvas client with ETag / `If-Modified-Since` conditional revalidation, rate-limit header awareness, and automatic recovery of HTML-embedded Canvas files when the Files tab returns HTTP `403`.
  - Archives active and concluded courses, syllabi, modules, pages, files, assignments, student submissions, rubrics, instructor feedback, announcements, and discussions.
  - 4-tier external link pipeline (Canvas internal, downloadable external documents/PDFs/arXiv, offline readable web articles via readability + localized images, and honest Tier 4 bookmarks for paywalled/gated/streaming resources without bypassing paywalls or DRM) plus bounded 2-hop same-host/same-prefix course-website PDF harvesting.
  - Manual local file attachment to bookmarked readings and offline submissions.
- **Read-Only Gradescope Connector:**
  - Isolated WebView SSO sign-in with polite `450–700 ms` request pacing and cross-origin S3 credential stripping.
  - Automatic and manual course & assignment matching to Canvas courses.
  - Archives original and graded annotated PDFs, structured rubric breakdowns, regrade requests, and programming autograder outputs directly into **My Work** and SQLite FTS5.
- **Portable Dual-Layer Local Vault (Zero Lock-In):**
  - Stores clean Markdown with YAML frontmatter alongside original PDFs, slides, code, and submissions in human-readable folders indexed by `.locker/locker.db` (SQLite + WAL + FTS5).
  - Customizable folder layout presets (`term_course_category`, `course_module`, `term_course_flat`, and custom templates) with live tree preview and atomic, non-destructive vault reorganization without re-downloading.
- **Calm Study Workspace & Inline Readers:**
  - Home Dashboard ("Your Vault") separating Active Courses folios from the Past Courses ledger with term display normalization.
  - Unified Course Hub, side-by-side **My Work** portfolio (Assignment Prompt ↔ Submission, Rubric & Feedback), and Referenced Readings Tray.
  - Inline viewers for PDFs (`pdf.js` with `isEvalSupported: false`), Clean Reader / Original HTML snapshots, syntax-highlighted code, CSV/TSV tables, Jupyter `.ipynb` notebooks, and media files.
  - Instant full-text search (`⌘K` / `Ctrl+K`) indexing PDF, DOCX, PPTX, Markdown, HTML, code, `.ipynb`, posts, and submissions.
  - Light ("Gallery Paper"), Dark ("Midnight Library"), and System themes, 4 accent presets (`Cobalt Ink`, `Iris Violet`, `Botanical Pine`, `Graphite Ink`), and an optional skippable Launch Animatic.
- **Background Auto-Sync & Course Discovery:**
  - Configurable cadence (`Off`, `On launch`, `Every 6 hours`, `Every 12 hours`, `Daily`), per-course sync policies (`auto`, `always`, `manual`), and automatic new-course discovery notifications.
- **Export to Gemini Notebook (Smart Bundler & Dual Delivery):**
  - Pure-Rust 3-tier Smart Bundler with 5-bucket content recipes (Course materials, Assignments & rubrics, Class Q&A, My work, Code & notebooks), `lopdf` module PDF merging, Split-into-2 balancing, and plan-tier source caps (`Free: 50`, `Plus: 100`, `Pro: 300`, `Ultra: 500`).
  - Dual delivery: zero-auth **Local Notebook Pack** export (works immediately on every build and school/Workspace account) and **Direct Google OAuth 2.0 + PKCE** upload, incremental SHA-256 delta append, scope expansion, and remote notebook rename for personal `@gmail.com` accounts (with optional Bring-Your-Own Desktop OAuth client override).
- **Demo Mode & Cross-Platform Support:**
  - One-click **Explore Demo Vault** on first launch plus `--demo` / `LOCKER_DEMO=1` flags seeding realistic Pacific Tech University sample courses, formatted PDFs, Gradescope submissions, CSV data, and FTS5 search.
  - Native macOS, Windows, and Linux builds with OS-adaptive file manager labels, keyboard shortcut badges, and custom protocol origin handling (`locker-asset://localhost` and `http://locker-asset.localhost`).
- **Security Hardening & Open-Source Governance:**
  - Envelope-encrypted credential storage (`XChaCha20-Poly1305` + OS Keychain under `io.github.dedding5351.locker`), sandboxed `locker-asset` protocol isolated to the `"main"` WebView, SSRF + DNS-rebinding guards, executable open-in-default-app denylist, and ZIP XML decompression caps.
  - Cross-platform GitHub Actions CI, multi-platform release packaging workflow with `SHA256SUMS.txt`, Dependabot, issue/PR templates, `SECURITY.md`, `CODE_OF_CONDUCT.md`, `THIRD_PARTY_NOTICES.md`, and public `docs/` guides.

[0.1.4]: https://github.com/dedding5351/locker/compare/v0.1.3...v0.1.4
[0.1.3]: https://github.com/dedding5351/locker/compare/v0.1.2...v0.1.3
[0.1.2]: https://github.com/dedding5351/locker/compare/v0.1.1...v0.1.2
[0.1.1]: https://github.com/dedding5351/locker/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/dedding5351/locker/releases/tag/v0.1.0
