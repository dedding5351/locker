# Testing & Local Development Harness

Locker's test suite is **100% offline and deterministic**. Zero tests require live university credentials, real Canvas/Gradescope accounts, or external internet access. Every institutional API, S3 redirect, external web page, and Google OAuth/Notebook endpoint is emulated in-process using local **Axum** servers bound to ephemeral `127.0.0.1:0` ports.

---

## 1. Quick Check Commands (CI Parity)

Run these commands locally before opening a pull request — they match `.github/workflows/ci.yml`:

```bash
# Frontend checks
pnpm typecheck
pnpm lint
pnpm format:check
pnpm test
pnpm build

# Rust backend checks
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
cargo clippy --manifest-path src-tauri/Cargo.toml --locked --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml --locked

# Release manifest generator checks
node --test .github/scripts/generate-latest-manifest.test.mjs
```

---

## 2. Frontend Test Suites (Vitest + React Testing Library)

Frontend tests live under `src/__tests__/` and run in `jsdom`:

```bash
# Run all frontend tests once
pnpm test

# Watch mode while iterating
pnpm test:watch

# Run a single test file
pnpm test src/__tests__/command-palette.test.tsx
```

Major frontend test suites include:

- **Core workflows:** `app.test.tsx`, `onboarding.test.tsx`, `homescreen-redesign.test.tsx`, `ux-overhaul-workflows.test.tsx`
- **Course & readers:** `course-hub.test.tsx`, `views-and-readers.test.tsx`, `deep-harvested-page.test.tsx`, `command-palette.test.tsx`
- **Accounts, sync & connectors:** `add-courses-and-accounts.test.tsx`, `auto-sync.test.tsx`, `sync-center.test.tsx`, `sync-store.test.ts`, `external-platforms.test.tsx`
- **Gemini Notebook:** `gemini-notebook.test.tsx`
- **Display & formatting:** `course-display.test.ts`, `term.test.ts`, `settings.test.tsx`, `launch-animatic.test.tsx`

---

## 3. Rust Unit & Offline Axum Integration Suites

Run the full Rust test suite or target an individual integration test binary:

```bash
# All unit + integration tests
cargo test --manifest-path src-tauri/Cargo.toml --locked

# Individual integration suites
cargo test --manifest-path src-tauri/Cargo.toml --locked --test canvas_client_tests
cargo test --manifest-path src-tauri/Cargo.toml --locked --test e2e_sync
cargo test --manifest-path src-tauri/Cargo.toml --locked --test gradescope_tests
cargo test --manifest-path src-tauri/Cargo.toml --locked --test e2e_external_platforms
cargo test --manifest-path src-tauri/Cargo.toml --locked --test gemini_notebook_tests
```

> Note: `gemini_notebook_tests.rs` contains a single `#[ignore]` opt-in live smoke test for manual maintainer verification; it never runs under standard `cargo test`.

### Extending the Offline Axum Mock Harnesses

All integration harnesses bind to `127.0.0.1:0` and clean up automatically via `Drop`:

#### 1. Mock Canvas & External Web Harness (`src-tauri/tests/common/mock_canvas.rs`)

`MockCanvasHarness` spins up three coordinated local HTTP servers:

- **Mock Canvas server:** Emulates Canvas REST endpoints (`/api/v1/users/self`, `/api/v1/courses`, modules, pages, files, assignments, submissions, announcements, discussions), RFC 5988 `Link` pagination, cookie & PAT authentication, configurable session expiry (`Unauthorized401`, `SsoRedirect302`, `HtmlLoginPage200`), rate-limit bursts (`429` / `403` + `Retry-After`), ETag `304 Not Modified`, and hidden Files-tab `403 Forbidden` courses.
- **Mock S3 download server:** Serves pre-signed binary downloads and fails the test if any Canvas `Cookie` or `Authorization` header leaks cross-origin.
- **Mock External Web server:** Serves downloadable PDFs, readable HTML articles with images, 2-hop course-website table-of-contents pages, and paywalled/auth-gated URLs (`Forbidden403`, `LoginRedirect302`).

When adding a new Canvas sync or harvester scenario:

1. Add a toggle or fixture flag to `MockCanvasConfig` (defaulting to `false` so existing tests stay unchanged).
2. Add the route or behavior in `mock_canvas.rs` using **100% synthetic data**.
3. Write an end-to-end assertion in `src-tauri/tests/e2e_sync.rs` (or `canvas_client_tests.rs`) verifying SQLite rows, vault disk files, FTS5 search hits, and zero credential leaks.

#### 2. Mock Gradescope Harness (`src-tauri/tests/common/mock_gradescope.rs`)

`MockGradescopeHarness` starts a 2-server mock (Gradescope HTML/JSON + Mock S3 with strict cookie/auth leak assertions). `MockGradescopeConfig` lets you simulate:

- Session expiry modes (`Redirect302ToLogin`, `Unauthorized401`, `HtmlLoginPage200`)
- Rate-limit bursts
- Cloudflare anti-bot challenges (`HeaderAndHtml403`, `HtmlOnly403`, `HeaderOnly503`)
- Graded annotated PDFs, original PDFs, rubrics, regrades, and programming ZIP archives

Use `GradescopeClientConfig::for_tests()` in tests (`request_delay_ms: 0`, `allow_localhost_http: true`) so suites finish in milliseconds while production builds retain `450–700 ms` polite pacing. Add connector unit tests to `gradescope_tests.rs` and full Canvas + Gradescope + FTS5 scenarios to `e2e_external_platforms.rs`.

#### 3. Mock Google OAuth & Gemini Notebook Harness (`src-tauri/tests/gemini_notebook_tests.rs`)

`gemini_notebook_tests.rs` embeds an in-process Axum mock for Google OAuth (`/o/oauth2/v2/auth`, `/token`, `/v1/userinfo`) and `notebook.googleapis.com/v1` (via `GoogleOAuthEndpoints::for_mock_server(...)`). It verifies PKCE `S256` challenge/verifier exchange, constant-time `state` validation, omission of `x-goog-user-project` when Quota Project ID is unset, Workspace `403` / uninitialized `404` error handling, `429` retry backoff, incremental SHA-256 append, scope expansion, remote `PATCH` rename, and atomic Local Notebook Pack generation.

---

## 4. Demo Mode, CLI Flags & Environment Variables

Locker provides built-in demo fixtures and environment switches for fast manual QA without connecting a live school account:

| Switch / Variable | Example | Behavior |
| :--- | :--- | :--- |
| `--demo` or `LOCKER_DEMO=1` | `LOCKER_DEMO=1 pnpm tauri dev` | Auto-seeds the offline **Pacific Tech University** Demo Vault (`CS 101`, `PHIL 204`, `MATH 240`) with formatted PDFs, Gradescope submissions, CSV data, a sample Gemini Notebook, and FTS5 indexing. |
| `LOCKER_VAULT_ROOT` | `LOCKER_VAULT_ROOT=/tmp/locker-qa pnpm tauri dev` | Launches Locker against an isolated vault folder instead of `~/Documents/Locker` (does not overwrite your persisted app config). |
| `LOCKER_USE_OS_KEYCHAIN=1` | `LOCKER_USE_OS_KEYCHAIN=1 pnpm tauri dev` | Forces the native OS credential store (`OsKeyringBackend`) in debug builds instead of the default `DevFileMasterKeyBackend`. |
| `LOCKER_ALLOW_LOCALHOST_HTTP=1` | `LOCKER_ALLOW_LOCALHOST_HTTP=1 pnpm tauri dev` | Allows `http://127.0.0.1` / `http://localhost` origins in Canvas, Gradescope, and Harvester clients for manual testing against local mock servers. |
| `RUST_LOG` | `RUST_LOG=locker=debug pnpm tauri dev` | Controls `tracing-subscriber` log level (default: `locker=info`). |
| Browser preview (`pnpm dev`) | `pnpm dev` | Runs the React UI in a standard browser on `http://localhost:1420` backed by the lazy-loaded browser mock provider (`src/lib/demo-provider.ts`). |

### Combining Demo Mode with an Isolated Vault

To explore Demo Mode cleanly without writing demo folders into `~/Documents/Locker`:

```bash
LOCKER_DEMO=1 LOCKER_VAULT_ROOT=/tmp/locker-demo-vault pnpm tauri dev
```
