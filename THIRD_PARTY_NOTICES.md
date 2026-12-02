# Third-Party Notices

**Locker** is licensed under the [MIT License](./LICENSE) (`Copyright (c) 2026 Locker Contributors`).

Binary distributions and source builds of Locker incorporate and bundle open-source fonts, JavaScript/TypeScript packages, and Rust crates from third-party contributors. We gratefully acknowledge these projects and preserve their required license notices below.

---

## Bundled Fonts (SIL Open Font License 1.1)

Locker bundles two variable typefaces locally so offline viewing never makes external font CDN requests:

### 1. Plus Jakarta Sans

- **Package:** `@fontsource-variable/plus-jakarta-sans`
- **Copyright:** Copyright 2020 The Plus Jakarta Sans Project Authors (`https://github.com/tokotype/PlusJakartaSans`)
- **License:** SIL Open Font License 1.1 (`OFL-1.1`) — [https://openfontlicense.org/open-font-license-official-text/](https://openfontlicense.org/open-font-license-official-text/)
- **Notice:** Font software is distributed under the terms of the SIL Open Font License 1.1, which permits free use, study, modification, and redistribution with the reserved font name conditions and requirement that the font software itself not be sold standalone and must carry the OFL-1.1 notice when redistributed.

### 2. JetBrains Mono

- **Package:** `@fontsource-variable/jetbrains-mono`
- **Copyright:** Copyright 2020 The JetBrains Mono Project Authors (`https://github.com/JetBrains/JetBrainsMono`)
- **License:** SIL Open Font License 1.1 (`OFL-1.1`) — [https://openfontlicense.org/open-font-license-official-text/](https://openfontlicense.org/open-font-license-official-text/)
- **Notice:** Font software is distributed under the terms of the SIL Open Font License 1.1 with its reserved font name and redistribution conditions preserved.

---

## Frontend Libraries (JavaScript / TypeScript)

### Apache License 2.0

The following bundled frontend libraries are licensed under the **Apache License, Version 2.0** ([https://www.apache.org/licenses/LICENSE-2.0](https://www.apache.org/licenses/LICENSE-2.0)):

| Package | Purpose | Upstream / Copyright |
| :--- | :--- | :--- |
| `pdfjs-dist` | Inline PDF rendering (`pdf.js`) | Mozilla Foundation (`https://github.com/mozilla/pdf.js`) |
| `class-variance-authority` | Component style variants | Joe Bell (`https://github.com/joe-bell/cva`) |
| `@tauri-apps/api`, `@tauri-apps/plugin-dialog`, `@tauri-apps/plugin-opener` | Tauri v2 desktop IPC & native plugins | Tauri Programme within The Commons Conservancy (MIT OR Apache-2.0) |

### BSD 3-Clause License

| Package | Purpose | License & Copyright |
| :--- | :--- | :--- |
| `highlight.js` | Syntax highlighting for code & Markdown readers | BSD-3-Clause — Copyright (c) 2006, Ivan Sagalaev and contributors (`https://github.com/highlightjs/highlight.js`) |

> Redistribution and use in source and binary forms, with or without modification, are permitted under the BSD 3-Clause License provided that copyright notices, conditions, and disclaimers are retained and the names of the copyright holders or contributors are not used to endorse derived products without prior written permission.

### ISC License

| Package | Purpose | License & Copyright |
| :--- | :--- | :--- |
| `lucide-react` | Vector icon set | ISC — Portions Copyright (c) Lucide Contributors; Portions Copyright (c) Cole Bemis 2013–2023 (MIT) (`https://github.com/lucide-icons/lucide`) |

### MIT-Licensed Frontend Ecosystem

Locker's UI also builds on MIT-licensed libraries including:

- **React & React DOM** (`react`, `react-dom`) — Meta Platforms, Inc. and affiliates
- **Radix UI Primitives** (`@radix-ui/react-*`) — WorkOS
- **TanStack Query** (`@tanstack/react-query`) — Tanner Linsley & TanStack contributors
- **Zustand** (`zustand`) — Paul Henschel & Poimandres contributors
- **Markdown pipeline** (`react-markdown`, `remark-gfm`, `rehype-highlight`) — Titus Wormer & unified collective
- **UI & styling utilities** (`cmdk`, `clsx`, `sonner`, `tailwind-merge`, `tailwindcss`, `tw-animate-css`)

---

## Backend Crates (Rust / Tauri v2)

Locker's Rust backend (`src-tauri/Cargo.toml` and `src-tauri/Cargo.lock`) uses crates primarily dual-licensed under **MIT OR Apache-2.0**, plus individual **MIT**, **Apache-2.0**, **ISC**, **MPL-2.0**, **Zlib**, and **Unicode-3.0** dependencies:

| Crate / Ecosystem | Purpose | License |
| :--- | :--- | :--- |
| `tauri`, `tauri-build`, `tauri-plugin-dialog`, `tauri-plugin-opener` | Desktop application runtime, WebView & native dialogs | Apache-2.0 OR MIT |
| `tokio`, `tokio-util`, `futures` | Async runtime and streams | MIT / Apache-2.0 OR MIT |
| `reqwest`, `rustls`, `http`, `url`, `percent-encoding`, `mime_guess`, `regex` | Pure-Rust TLS HTTP client and URL/MIME handling | MIT OR Apache-2.0 (and ISC/Apache-2.0/MIT for crypto primitives such as `ring`/`aws-lc-rs`/`webpki-roots`) |
| `rusqlite` (with bundled SQLite), `r2d2`, `r2d2_sqlite` | Embedded SQLite + FTS5 local index (SQLite itself is Public Domain) | MIT (SQLite: Public Domain) |
| `keyring`, `chacha20poly1305`, `zeroize`, `sha2`, `hex` | OS credential manager integration & XChaCha20-Poly1305 envelope encryption | MIT OR Apache-2.0 |
| `ammonia`, `scraper`, `htmd` | HTML allowlist sanitization, CSS selector parsing, and HTML-to-Markdown conversion | MIT OR Apache-2.0 / ISC / Apache-2.0 |
| `lopdf`, `pdf-extract`, `zip`, `quick-xml` | PDF merging/text extraction and Office XML parsing | MIT |
| `serde`, `serde_json`, `thiserror`, `chrono`, `uuid`, `dirs`, `tempfile`, `tracing`, `tracing-subscriber` | Serialization, error handling, time, filesystem, and structured logging | MIT OR Apache-2.0 / MIT |

---

## Verifying Exact Dependency Licenses Locally

For the complete transitive dependency graph and exact per-version license metadata pinned to your checkout, inspect the lockfiles (`pnpm-lock.yaml` and `src-tauri/Cargo.lock`) or run standard license inspection tools:

```bash
# JavaScript / TypeScript dependencies
pnpm licenses list

# Rust dependencies (requires cargo-about or cargo-license)
cargo metadata --manifest-path src-tauri/Cargo.toml --format-version 1
```
