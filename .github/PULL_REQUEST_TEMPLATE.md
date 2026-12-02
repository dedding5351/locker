## Summary

<!-- Concise summary of what this PR changes and why. -->

Fixes #

## Changes

-
-

## Security, Privacy & Core Invariants Checklist

- [ ] **Read-only institutional boundary:** No `POST`, `PUT`, `PATCH`, or `DELETE` requests added against Canvas or Gradescope; polite pacing (`450–700 ms`) preserved on Gradescope; no cookies or `Authorization` headers forwarded cross-origin (e.g., S3 redirects or external links).
- [ ] **Gemini Notebook write boundary & secrets:** Any outbound write calls remain scoped strictly to user-initiated `notebook.googleapis.com/v1` actions, and no OAuth client secrets or tokens are committed.
- [ ] **Zero real PII in code & tests:** All test fixtures, mock domains, course titles, instructor names, and screenshots are 100% synthetic (no real student records, personal emails, or real faculty names).
- [ ] **No paywall/DRM bypasses:** External link harvesting respects authentication gates, paywalls, and streaming embeds as Tier 4 bookmarks.

## Verification

- [ ] `pnpm typecheck`
- [ ] `pnpm lint`
- [ ] `pnpm format:check`
- [ ] `pnpm test`
- [ ] `pnpm build`
- [ ] `cargo fmt --manifest-path src-tauri/Cargo.toml -- --check`
- [ ] `cargo clippy --manifest-path src-tauri/Cargo.toml --locked --all-targets -- -D warnings`
- [ ] `cargo test --manifest-path src-tauri/Cargo.toml --locked`
