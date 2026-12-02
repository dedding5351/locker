# Contributing to Locker

Thank you for your interest in contributing to **Locker**! We welcome bug reports, documentation improvements, cross-platform polish, accessibility enhancements, and well-tested features.

Please read our [Code of Conduct](./CODE_OF_CONDUCT.md) and [Security Policy](./SECURITY.md) before participating.

---

## Core Invariants (Non-Negotiable)

Every pull request must preserve these architectural and ethical boundaries:

1. **Strictly Read-Only Against Canvas:**
   - `CanvasClient` must issue **only** `GET` and `HEAD` requests. Never add `POST`, `PUT`, `PATCH`, or `DELETE` calls against Canvas APIs.
2. **Read-Only & Politely Paced Against Gradescope:**
   - `GradescopeClient` must issue **only** `GET` and `HEAD` requests, retain human-paced sequential throttling (`450–700 ms` with jitter in production defaults), and halt cleanly on Cloudflare anti-bot challenges without attempting to evade them.
   - Never forward Canvas or Gradescope cookies or `Authorization` headers across origins (including S3 pre-signed download redirects or external reading domains).
3. **Explicit Write Boundary for Gemini Notebook:**
   - Outbound writes occur **only** when explicitly initiated by the user against Google's `notebook.googleapis.com/v1` API (notebook creation, source upload, incremental append, or remote rename) using PKCE (`S256`) OAuth 2.0.
   - **Never commit Google OAuth client secrets, API keys, or tokens** anywhere in the repository. Official builds inject optional secrets via CI environment variables (`LOCKER_GOOGLE_OAUTH_CLIENT_ID` / `LOCKER_GOOGLE_OAUTH_CLIENT_SECRET`); source builds always work via Local Notebook Pack and BYO OAuth.
4. **Credential, Privacy & Ethical Harvesting Safety:**
   - Keep credentials strictly outside `.locker/locker.db` and outside the user's vault directory, encrypted via `EncryptedCredentialStore` (`XChaCha20-Poly1305` + OS Keychain service `io.github.dedding5351.locker`). Never log secrets or tokens.
   - Never attempt to bypass paywalls, login gates, CAPTCHAs, or DRM streaming platforms.
5. **Zero-PII Synthetic Test Data:**
   - All unit tests, integration fixtures, mock domains, course codes, faculty names, student names, and screenshots must be **100% synthetic** (for example, `Pacific Tech University`, `canvas.northstate.edu`, `canvas.westbridge.edu`, fictional instructors). Never include real student records, real faculty names, personal email addresses, or real institutional exports in commits or PRs.
6. **Zero Lock-In Local Vault:**
   - Preserve human-readable Markdown + YAML frontmatter and original files on disk. Vault reorganization operations must remain atomic and non-destructive.

---

## Repository & Module Layout

```text
locker/
├── src/                           # React 19 + TypeScript + Tailwind CSS v4 frontend
│   ├── components/
│   │   ├── accounts/              # Multi-account Canvas, Gradescope & Gemini auth UI
│   │   ├── course/                # Course Hub, Overview, Modules, Files, Posts
│   │   ├── dashboard/             # Home Dashboard ("Your Vault")
│   │   ├── launch/                # Brand mark & optional Launch Animatic
│   │   ├── layout/                # AppShell, LeftRail, WindowTitleBar, SplitInspector
│   │   ├── my-work/               # Side-by-side Prompt <-> Submission & Gradescope cards
│   │   ├── notebook/              # Gemini Notebook Export / Expand Scope modal & menu
│   │   ├── onboarding/            # First-run wizard (SSO, PAT, Explore Demo Vault)
│   │   ├── readers/               # PDF.js, Clean Reader/HTML, Code/CSV/ipynb, Media, Readings Tray
│   │   ├── search/                # Command Palette (Cmd/Ctrl+K) FTS5 search
│   │   ├── settings/              # Vault Layout Tree, Auto-Sync, Appearance, Integrations
│   │   ├── sync/                  # Sync Drawer, DiscoveredCoursesStrip
│   │   └── ui/                    # Radix UI + Tailwind primitives
│   ├── lib/                       # IPC bindings, shared types, OS helpers, vault presets, lazy demo provider
│   ├── stores/                    # Zustand stores (ui-store, sync-store, notebook-store)
│   └── __tests__/                 # Vitest + React Testing Library suites
├── src-tauri/                     # Tauri v2 Rust backend
│   ├── src/
│   │   ├── auth/                  # Envelope encryption, OS keyring, SSO WebView login
│   │   ├── canvas/                # Strictly read-only Canvas REST client & pagination
│   │   ├── commands/              # Tauri IPC handlers (auth, vault, library, sync, connector, notebook, search)
│   │   ├── connectors/            # Read-only Gradescope client & Canvas/Gradescope matcher
│   │   ├── db/                    # Pooled SQLite WAL, schema migrations, repositories
│   │   ├── demo/                  # Offline Pacific Tech Demo Vault seeder & formatted PDF builder
│   │   ├── harvester/             # 4-tier URL classifier, SSRF downloader, HTML parser, readability
│   │   ├── notebook/              # 3-tier Smart Bundler, converters, lopdf merge, Local Pack, Google OAuth/API
│   │   ├── search/                # PDF/DOCX/PPTX/ipynb text extractors & SQLite FTS5 query engine
│   │   ├── sync/                  # Course sync engine, orchestrator, auto-sync scheduler, reconciliation
│   │   ├── vault/                 # Layout templates, path sanitizer, atomic organizer, locker-asset protocol
│   │   ├── models.rs              # Shared Rust <-> TypeScript IPC domain models
│   │   └── lib.rs                 # App bootstrap, protocol registration, IPC handler table
│   └── tests/                     # Offline Axum integration suites & mock servers
├── docs/                          # Public architecture, setup, Gemini Notebook & testing guides
└── .github/                       # CI/CD workflows, Dependabot, issue & PR templates
```

For a deeper technical walkthrough, read [docs/architecture.md](./docs/architecture.md).

---

## Local Development Setup

### Prerequisites

Install **Node.js 22+**, **pnpm 10+**, **Rust stable** (MSRV `1.90+`), and platform Tauri v2 dependencies (see the copy-pasteable per-OS prerequisite blocks in [README.md](./README.md#build-from-source)).

```bash
pnpm install
```

### Debug vs. Release Credential Store Behavior

- **Debug builds (`pnpm tauri dev`):** Under `#[cfg(debug_assertions)]`, Locker defaults to `DevFileMasterKeyBackend`, storing an owner-only (`0600`) master key in `dev-master.key` alongside an isolated `credentials.dev.enc` file inside the OS app-data directory. This prevents repeated macOS Keychain ACL prompts every time an ad-hoc dev binary recompiles, and keeps dev credentials isolated from any release installation.
- **Testing OS Keychain in dev:** Set `LOCKER_USE_OS_KEYCHAIN=1` before launching `pnpm tauri dev` to use the native OS credential store (`io.github.dedding5351.locker` + `credentials.enc`).
- **Release builds (`pnpm tauri build` & installers):** `DevFileMasterKeyBackend` is compiled out (`#[cfg(any(debug_assertions, test))]`); release binaries **always** use the OS credential store unconditionally.

### Running Locally

```bash
# Full Tauri desktop app in dev mode
pnpm tauri dev

# Launch directly into an isolated Demo Vault (recommended for UI/UX development)
LOCKER_DEMO=1 LOCKER_VAULT_ROOT=/tmp/locker-dev-vault pnpm tauri dev

# Fast browser-only frontend preview (uses lazy-loaded demo-provider.ts)
pnpm dev
```

---

## Verification Checklist

Run every check below before pushing your branch — CI enforces all of them across macOS, Windows, and Linux:

```bash
# Frontend
pnpm typecheck
pnpm lint
pnpm format:check
pnpm test
pnpm build

# Rust backend
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
cargo clippy --manifest-path src-tauri/Cargo.toml --locked --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml --locked
```

To auto-format frontend files, run `pnpm format`; for Rust files, run `cargo fmt --manifest-path src-tauri/Cargo.toml`.

See [docs/testing.md](./docs/testing.md) for instructions on targeting specific test suites and extending the offline Axum Mock Canvas, Mock Gradescope, and Mock Google OAuth harnesses.

---

## Submitting a Pull Request

1. Fork the repository and create a focused feature or fix branch from `main`.
2. Add or update unit/integration tests covering your changes (using synthetic fixtures only).
3. Update relevant documentation in `README.md` or `docs/` when changing user-facing behavior or settings.
4. Ensure all frontend and Rust verification commands pass with zero warnings.
5. Open a pull request and complete the checklist in `.github/PULL_REQUEST_TEMPLATE.md`.
