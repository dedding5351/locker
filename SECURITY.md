# Security Policy

Locker handles sensitive academic credentials — including university Canvas SSO session cookies, Canvas Personal Access Tokens (PATs), Gradescope session cookies, and optional Google OAuth 2.0 tokens. Protecting those credentials and keeping your local academic vault strictly private is a core design priority.

## Supported Versions

| Version | Supported |
| :--- | :--- |
| `0.1.x` | Yes |
| `< 0.1.0` | No |

## Reporting a Vulnerability

**Please do not report security vulnerabilities through public GitHub issues, discussions, or pull requests.**

Instead, report vulnerabilities privately through **GitHub Security Advisories**:

- **Private Vulnerability Report:** [https://github.com/dedding5351/locker/security/advisories/new](https://github.com/dedding5351/locker/security/advisories/new)

### What to Include

- A clear description of the issue and potential security impact.
- Affected platform(s) (macOS, Windows, Linux) and Locker version or commit SHA.
- Step-by-step reproduction instructions using synthetic test data or Locker's offline mock servers.
- Any proposed fix or mitigation, if you have one.

### Response Timeline

- **Initial acknowledgment:** Within 3 business days.
- **Triage & severity assessment:** Within 7 business days.
- **Remediation & coordinated disclosure:** Target 30 days for High/Critical issues, depending on complexity. Credit is given in release notes and advisories unless you prefer to remain anonymous.

---

## Never Share Sensitive Data in Public Issues or PRs

When opening bug reports, feature requests, or support questions, **never attach or paste**:

- **`.locker/locker.db`** (or `-wal` / `-shm` sidecar files) — contains your course catalog, grades, instructor feedback, and Canvas metadata, including temporary Canvas file `verifier` URLs.
- **`credentials.enc`**, **`credentials.dev.enc`**, or **`dev-master.key`** from the OS app-data directory.
- **Session cookies** (`canvas_session`, `_legacy_normandy_session`, `log_session_id`, `_gradescope_session`, `signed_token`) or **`Authorization` headers**.
- **Canvas Personal Access Tokens (PATs)** or **Google OAuth tokens / client secrets**.
- **Browser HAR files**, raw network captures, or unredacted screenshots showing tokens, private grades, or institutional identifiers you do not wish to make public.

If a maintainer asks for diagnostic logs, inspect them before uploading and redact institutional hostnames or personal filenames if desired.

---

## Security Architecture Summary

Locker follows defense-in-depth principles across credential storage, network boundaries, and local rendering:

### 1. Envelope-Encrypted Credential Storage

- **Release builds (`pnpm tauri build` & distributed installers):** Credentials are stored outside your vault folder in the OS app-data directory (`credentials.enc`), encrypted with **XChaCha20-Poly1305** authenticated encryption (`LCKR\x01` header bound as AAD, owner-only `0600` atomic writes on Unix, and `zeroize` memory scrubbing). The 32-byte master key lives exclusively in your native OS credential store under service identifier **`io.github.dedding5351.locker`** (macOS Keychain, Windows Credential Manager, or Linux FreeDesktop Secret Service via `keyring`).
- **Unsigned macOS releases & Keychain ACL prompts:** Until Apple Developer ID code signing and notarization are enabled, distributed macOS builds use ad-hoc code signatures. Replacing `/Applications/Locker.app` with a newer unsigned release changes the app's ad-hoc code hash, so macOS Keychain prompts once on first launch after an update to re-approve access to **`io.github.dedding5351.locker`** (click **Always Allow**). This is expected macOS Keychain access control — your master key, `credentials.enc`, and local vault remain untouched.
- **Debug builds (`pnpm tauri dev` only):** Under `#[cfg(debug_assertions)]`, Locker defaults to an isolated dev file-backed key (`dev-master.key` with `0600` permissions + `credentials.dev.enc` in the OS app-data directory) so ad-hoc recompiled dev binaries do not trigger repeated macOS Keychain ACL prompts. Set `LOCKER_USE_OS_KEYCHAIN=1` to force the OS credential manager during local development. `DevFileMasterKeyBackend` is compiled out of release builds via `#[cfg(any(debug_assertions, test))]`.
- **Zero credentials in SQLite or vault files:** Neither `.locker/locker.db` nor your Markdown/PDF vault files ever store cookies, PATs, or OAuth tokens.

### 2. Strict Network & Origin Isolation

- **Read-only institutional clients:** `CanvasClient` and `GradescopeClient` issue only `GET` and `HEAD` requests (plus polite `450–700 ms` pacing on Gradescope). Neither client ever mutates courses, submissions, or grades.
- **No cross-origin credential forwarding:** Canvas and Gradescope cookies / `Authorization` headers are stripped before following redirects to external hosts (such as S3 pre-signed download URLs) or external course reading domains.
- **SSRF protection:** External link harvesting and cross-origin downloads enforce HTTPS/HTTP scheme validation, block private/loopback/link-local/reserved IPv4 and IPv6 ranges (including DNS-rebinding protections), and enforce download size ceilings.
- **Explicit write boundary for Gemini Notebook:** Outbound write requests occur only when you explicitly trigger a Direct Upload, Incremental Append, or Remote Rename against `https://notebook.googleapis.com/v1` using PKCE (`S256`) + constant-time `state` Google Desktop OAuth 2.0.
- **Zero analytics or telemetry:** Locker collects and sends no analytics, crash reports, usage telemetry, machine identifiers, vault metadata, or account information.
- **Optional release update checks:** Release update notifications are enabled by default, throttled to at most once every 24 hours, and can be disabled at any time in **Settings → About & Updates** (manual checks remain available on demand). Checks run exclusively from the Rust backend using a dedicated, cookie-less `reqwest` client (`rustls-tls`) — never forwarding Canvas, Gradescope, or Google credentials and never widening the WebView Content Security Policy. Locker fetches only GitHub's static public `latest.json` release manifest (with a fallback to GitHub's public latest release endpoint when `latest.json` is absent), transmits zero device IDs, vault metadata, or user data, validates redirects and download links strictly against GitHub release hosts, and **never** automatically downloads or executes binaries.

### 3. Local Rendering & Vault Containment

- **Sandboxed custom protocol:** Local vault assets served over `locker-asset://localhost/...` (macOS/Linux) and `http://locker-asset.localhost/...` (Windows WebView2) enforce strict canonical path containment, restrict access to the `"main"` WebView, block `.locker/locker.db*` and `.locker/tmp/*`, restrict CORS to the Tauri app origin, send `X-Content-Type-Options: nosniff`, sandbox HTML/SVG snapshots, and serve `.js` as `text/plain`.
- **HTML & PDF safety:** Archived HTML snapshots are sanitized with `ammonia` and rendered in script-disabled sandboxed iframes; inline PDF rendering runs via `pdf.js` with `isEvalSupported: false`; Markdown links are validated against `^https?://` and opened via the OS browser rather than navigating the main WebView.
- **Executable & archive guards:** Opening synced files in OS default applications blocks `.locker/` internals and executable/script extensions (`.command`, `.sh`, `.app`, `.dmg`, `.pkg`, `.exe`, `.bat`, `.ps1`, `.msi`, etc.), and Office `.docx`/`.pptx`/`.xlsx` XML extractors enforce strict ZIP decompression caps.

For a deeper architectural walkthrough, see [docs/architecture.md](./docs/architecture.md).
