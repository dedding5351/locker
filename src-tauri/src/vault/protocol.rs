use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use http::{header, Method, Request, Response, StatusCode};
use percent_encoding::percent_decode_str;

use crate::error::LockerErrorCode;
use crate::vault::fs_ops::resolve_vault_path;

/// Custom URI scheme registered with Tauri for serving sandboxed local vault files.
pub const LOCKER_ASSET_SCHEME: &str = "locker-asset";

/// Handles a `locker-asset://` custom protocol request with strict vault sandbox containment
/// and full HTTP `Range` (`206 Partial Content`) support for `pdf.js` and HTML5 media playback.
pub fn handle_locker_asset_request(
    vault_root: &Path,
    request: Request<Vec<u8>>,
) -> Response<Vec<u8>> {
    let allowed_origin = allowed_cors_origin(
        request
            .headers()
            .get(header::ORIGIN)
            .and_then(|v| v.to_str().ok()),
    );

    let method = request.method().clone();
    if method != Method::GET && method != Method::HEAD {
        return plain_error_response(
            StatusCode::METHOD_NOT_ALLOWED,
            "Method not allowed",
            allowed_origin,
        );
    }

    let raw_uri = request.uri().to_string();
    let raw_path = request.uri().path();

    // Reject obvious traversal markers in either raw URI or path before decoding
    if contains_raw_traversal(&raw_uri) || contains_raw_traversal(raw_path) {
        return plain_error_response(
            StatusCode::FORBIDDEN,
            "Forbidden: path traversal detected",
            allowed_origin,
        );
    }

    let stripped = raw_path.trim_start_matches('/');
    if stripped.is_empty() {
        return plain_error_response(StatusCode::NOT_FOUND, "Not found", allowed_origin);
    }

    // Decode each path segment cleanly and reject any decoded traversal or separator injection
    let mut decoded_segments = Vec::new();
    for seg in stripped.split('/') {
        if seg.is_empty() {
            continue;
        }
        let decoded = match percent_decode_str(seg).decode_utf8() {
            Ok(s) => s.into_owned(),
            Err(_) => {
                return plain_error_response(
                    StatusCode::BAD_REQUEST,
                    "Invalid UTF-8 path encoding",
                    allowed_origin,
                );
            }
        };
        if decoded == ".."
            || decoded == "."
            || decoded.contains('/')
            || decoded.contains('\\')
            || decoded.contains('\0')
        {
            return plain_error_response(
                StatusCode::FORBIDDEN,
                "Forbidden: invalid path segment",
                allowed_origin,
            );
        }
        decoded_segments.push(decoded);
    }

    if decoded_segments.is_empty() {
        return plain_error_response(StatusCode::NOT_FOUND, "Not found", allowed_origin);
    }

    // Under `.locker/`, only `.locker/blobs/*` and `.locker/snapshots/*` may ever be served.
    // Internal database files (`.locker/locker.db*`), temp dirs (`.locker/tmp/*`), and packs
    // are strictly denied.
    if !is_allowed_locker_segments(&decoded_segments) {
        return plain_error_response(
            StatusCode::FORBIDDEN,
            "Forbidden: internal .locker resource is restricted",
            allowed_origin,
        );
    }

    let rel_path = decoded_segments.join("/");
    let resolved = match resolve_vault_path(vault_root, &rel_path) {
        Ok(p) => p,
        Err(err) => {
            return match err.code() {
                LockerErrorCode::CanvasForbidden => plain_error_response(
                    StatusCode::FORBIDDEN,
                    "Forbidden: path escapes vault",
                    allowed_origin,
                ),
                _ => plain_error_response(StatusCode::NOT_FOUND, "Not found", allowed_origin),
            };
        }
    };

    // Re-check canonical relative segments after symlink resolution so an in-vault symlink
    // cannot point into `.locker/locker.db*` or `.locker/tmp/*`.
    if let Ok(canonical_root) = fs::canonicalize(vault_root) {
        if let Ok(rel_canonical) = resolved.strip_prefix(&canonical_root) {
            let canon_segments: Vec<String> = rel_canonical
                .components()
                .filter_map(|c| match c {
                    std::path::Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
                    _ => None,
                })
                .collect();
            if !is_allowed_locker_segments(&canon_segments) {
                return plain_error_response(
                    StatusCode::FORBIDDEN,
                    "Forbidden: internal .locker resource is restricted",
                    allowed_origin,
                );
            }
        }
    }

    let meta = match fs::metadata(&resolved) {
        Ok(m) if m.is_file() => m,
        _ => return plain_error_response(StatusCode::NOT_FOUND, "Not found", allowed_origin),
    };

    let file_len = meta.len();
    let content_type = detect_mime_type(&resolved);
    let needs_sandbox_csp = requires_sandbox_csp(&content_type);

    // Handle optional HTTP Range header
    if let Some(range_header) = request.headers().get(header::RANGE) {
        let Ok(range_str) = range_header.to_str() else {
            return range_not_satisfiable(file_len, allowed_origin);
        };
        let Some((start, end)) = parse_byte_range(range_str, file_len) else {
            return range_not_satisfiable(file_len, allowed_origin);
        };

        let chunk_len = end - start + 1;
        let body = if method == Method::HEAD {
            Vec::new()
        } else {
            match read_file_range(&resolved, start, chunk_len) {
                Ok(bytes) => bytes,
                Err(_) => {
                    return plain_error_response(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "Failed to read file range",
                        allowed_origin,
                    );
                }
            }
        };

        let mut builder = Response::builder()
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_TYPE, content_type)
            .header(header::ACCEPT_RANGES, "bytes")
            .header(
                header::CONTENT_RANGE,
                format!("bytes {start}-{end}/{file_len}"),
            )
            .header(header::CONTENT_LENGTH, chunk_len.to_string())
            .header(header::CACHE_CONTROL, "no-cache");
        builder = apply_security_and_cors_headers(builder, allowed_origin, needs_sandbox_csp);
        return builder.body(body).expect("valid 206 response");
    }

    // Full 200 OK response
    let body = if method == Method::HEAD {
        Vec::new()
    } else {
        match fs::read(&resolved) {
            Ok(bytes) => bytes,
            Err(_) => {
                return plain_error_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Failed to read file",
                    allowed_origin,
                );
            }
        }
    };

    let mut builder = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, file_len.to_string())
        .header(header::CACHE_CONTROL, "no-cache");
    builder = apply_security_and_cors_headers(builder, allowed_origin, needs_sandbox_csp);
    builder.body(body).expect("valid 200 response")
}

/// Validates that paths under `.locker/` only access `.locker/blobs/<...>` or
/// `.locker/snapshots/<...>`. Any other `.locker/*` entry (e.g. `locker.db*`, `tmp/*`) is denied.
fn is_allowed_locker_segments(segments: &[String]) -> bool {
    let Some(first) = segments.first() else {
        return false;
    };
    if !first.eq_ignore_ascii_case(".locker") {
        return true;
    }
    if segments.len() < 3 {
        return false;
    }
    let second = &segments[1];
    second.eq_ignore_ascii_case("blobs") || second.eq_ignore_ascii_case("snapshots")
}

/// Reflects only exact Tauri app origins (plus Vite dev server under `debug_assertions`).
/// Never returns `*`.
pub(crate) fn allowed_cors_origin(origin: Option<&str>) -> Option<&'static str> {
    match origin? {
        "tauri://localhost" => Some("tauri://localhost"),
        "http://tauri.localhost" => Some("http://tauri.localhost"),
        "https://tauri.localhost" => Some("https://tauri.localhost"),
        #[cfg(debug_assertions)]
        "http://localhost:1420" => Some("http://localhost:1420"),
        _ => None,
    }
}

fn requires_sandbox_csp(content_type: &str) -> bool {
    let essence = content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    matches!(
        essence.as_str(),
        "text/html" | "application/xhtml+xml" | "image/svg+xml"
    )
}

fn apply_security_and_cors_headers(
    mut builder: http::response::Builder,
    allowed_origin: Option<&'static str>,
    sandbox_csp: bool,
) -> http::response::Builder {
    builder = builder
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(header::VARY, "Origin");
    if let Some(origin) = allowed_origin {
        builder = builder.header(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
    }
    if sandbox_csp {
        builder = builder.header(header::CONTENT_SECURITY_POLICY, "sandbox");
    }
    builder
}

fn contains_raw_traversal(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    lower.contains("/../")
        || lower.ends_with("/..")
        || lower.starts_with("../")
        || lower == ".."
        || lower.contains("%2e%2e")
        || lower.contains("%2f..")
        || lower.contains("..%2f")
        || lower.contains('\\')
        || lower.contains("%5c")
}

fn detect_mime_type(path: &Path) -> String {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("html" | "htm") => "text/html; charset=utf-8".to_string(),
        Some("md" | "markdown") => "text/markdown; charset=utf-8".to_string(),
        Some("css") => "text/css; charset=utf-8".to_string(),
        Some("js" | "mjs" | "cjs") => "text/plain; charset=utf-8".to_string(),
        Some("json" | "ipynb") => "application/json; charset=utf-8".to_string(),
        Some("svg") => "image/svg+xml".to_string(),
        Some("pdf") => "application/pdf".to_string(),
        _ => {
            let guessed = mime_guess::from_path(path)
                .first_or_octet_stream()
                .essence_str()
                .to_string();
            if matches!(
                guessed.to_ascii_lowercase().as_str(),
                "text/javascript" | "application/javascript" | "application/x-javascript"
            ) {
                "text/plain; charset=utf-8".to_string()
            } else {
                guessed
            }
        }
    }
}

/// Parses a single HTTP `Range: bytes=...` header value against `file_len`.
/// Returns inclusive `(start, end)` byte offsets if satisfiable.
fn parse_byte_range(header_val: &str, file_len: u64) -> Option<(u64, u64)> {
    if file_len == 0 {
        return None;
    }
    let spec = header_val.trim().strip_prefix("bytes=")?;
    // Support the first range if multiple are comma-separated
    let first_range = spec.split(',').next()?.trim();
    let (start_str, end_str) = first_range.split_once('-')?;
    let start_str = start_str.trim();
    let end_str = end_str.trim();

    if start_str.is_empty() {
        // Suffix byte range: `bytes=-500`
        let suffix_len: u64 = end_str.parse().ok()?;
        if suffix_len == 0 {
            return None;
        }
        let start = file_len.saturating_sub(suffix_len);
        Some((start, file_len - 1))
    } else {
        let start: u64 = start_str.parse().ok()?;
        if start >= file_len {
            return None;
        }
        let end = if end_str.is_empty() {
            file_len - 1
        } else {
            let parsed_end: u64 = end_str.parse().ok()?;
            parsed_end.min(file_len - 1)
        };
        if start > end {
            return None;
        }
        Some((start, end))
    }
}

fn read_file_range(path: &Path, start: u64, len: u64) -> std::io::Result<Vec<u8>> {
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(start))?;
    let mut buf = Vec::with_capacity(len.min(8 * 1024 * 1024) as usize);
    file.take(len).read_to_end(&mut buf)?;
    Ok(buf)
}

fn plain_error_response(
    status: StatusCode,
    message: &str,
    allowed_origin: Option<&'static str>,
) -> Response<Vec<u8>> {
    let builder = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8");
    apply_security_and_cors_headers(builder, allowed_origin, false)
        .body(message.as_bytes().to_vec())
        .expect("valid error response")
}

fn range_not_satisfiable(file_len: u64, allowed_origin: Option<&'static str>) -> Response<Vec<u8>> {
    let builder = Response::builder()
        .status(StatusCode::RANGE_NOT_SATISFIABLE)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .header(header::CONTENT_RANGE, format!("bytes */{file_len}"));
    apply_security_and_cors_headers(builder, allowed_origin, false)
        .body(b"Range not satisfiable".to_vec())
        .expect("valid 416 response")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::asset_url_for_relative_path;
    use crate::vault::fs_ops::atomic_write_bytes;
    use tempfile::TempDir;

    #[test]
    fn protocol_serves_valid_files_ranges_and_blocks_traversal_and_symlinks() {
        let vault = TempDir::new().expect("vault");

        let rel = "2025 Fall/CS 101/Notes #1 (Final).pdf";
        let payload: Vec<u8> = (0..100u8).collect();
        atomic_write_bytes(&vault.path().join(rel), &payload).unwrap();

        // 1. Full 200 OK using deterministic asset_url_for_relative_path
        let url = asset_url_for_relative_path(rel);
        let req = Request::builder().uri(&url).body(Vec::new()).unwrap();
        let resp = handle_locker_asset_request(vault.path(), req);
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers().get(header::CONTENT_TYPE).unwrap(),
            "application/pdf"
        );
        assert_eq!(resp.headers().get(header::ACCEPT_RANGES).unwrap(), "bytes");
        assert_eq!(resp.body(), &payload);

        // 1b. Windows/Tauri http://locker-asset.localhost style URI also works seamlessly
        let http_style = if url.starts_with("locker-asset://localhost") {
            url.replace("locker-asset://localhost", "http://locker-asset.localhost")
        } else {
            url.replace("http://locker-asset.localhost", "locker-asset://localhost")
        };
        let http_req = Request::builder()
            .uri(&http_style)
            .body(Vec::new())
            .unwrap();
        let http_resp = handle_locker_asset_request(vault.path(), http_req);
        assert_eq!(http_resp.status(), StatusCode::OK);
        assert_eq!(http_resp.body(), &payload);

        // 2. HEAD returns empty body with Content-Length
        let head_req = Request::builder()
            .method(Method::HEAD)
            .uri(&url)
            .body(Vec::new())
            .unwrap();
        let head_resp = handle_locker_asset_request(vault.path(), head_req);
        assert_eq!(head_resp.status(), StatusCode::OK);
        assert_eq!(
            head_resp.headers().get(header::CONTENT_LENGTH).unwrap(),
            "100"
        );
        assert!(head_resp.body().is_empty());

        // 3. HTTP Range -> 206 Partial Content
        let range_req = Request::builder()
            .uri(&url)
            .header(header::RANGE, "bytes=10-25")
            .body(Vec::new())
            .unwrap();
        let range_resp = handle_locker_asset_request(vault.path(), range_req);
        assert_eq!(range_resp.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            range_resp.headers().get(header::CONTENT_RANGE).unwrap(),
            "bytes 10-25/100"
        );
        assert_eq!(
            range_resp.headers().get(header::CONTENT_LENGTH).unwrap(),
            "16"
        );
        assert_eq!(range_resp.body(), &payload[10..=25]);

        // 4. Suffix range `bytes=-10`
        let suffix_req = Request::builder()
            .uri(&url)
            .header(header::RANGE, "bytes=-10")
            .body(Vec::new())
            .unwrap();
        let suffix_resp = handle_locker_asset_request(vault.path(), suffix_req);
        assert_eq!(suffix_resp.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            suffix_resp.headers().get(header::CONTENT_RANGE).unwrap(),
            "bytes 90-99/100"
        );
        assert_eq!(suffix_resp.body(), &payload[90..100]);

        // 5. Out-of-bounds range -> 416 Range Not Satisfiable
        let oob_req = Request::builder()
            .uri(&url)
            .header(header::RANGE, "bytes=500-600")
            .body(Vec::new())
            .unwrap();
        let oob_resp = handle_locker_asset_request(vault.path(), oob_req);
        assert_eq!(oob_resp.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        assert_eq!(
            oob_resp.headers().get(header::CONTENT_RANGE).unwrap(),
            "bytes */100"
        );

        // 6. Missing file -> 404
        let missing_req = Request::builder()
            .uri("locker-asset://localhost/does-not-exist.pdf")
            .body(Vec::new())
            .unwrap();
        assert_eq!(
            handle_locker_asset_request(vault.path(), missing_req).status(),
            StatusCode::NOT_FOUND
        );

        // 7. Path traversal -> 403 Forbidden
        for bad_uri in [
            "locker-asset://localhost/../../etc/passwd",
            "locker-asset://localhost/%2e%2e/%2e%2e/etc/passwd",
            "locker-asset://localhost/2025%20Fall/../../../etc/passwd",
        ] {
            let bad_req = Request::builder().uri(bad_uri).body(Vec::new()).unwrap();
            let bad_resp = handle_locker_asset_request(vault.path(), bad_req);
            assert_eq!(
                bad_resp.status(),
                StatusCode::FORBIDDEN,
                "expected 403 for {bad_uri}"
            );
        }

        // 8. Symlink escape -> 403 Forbidden
        #[cfg(unix)]
        {
            let outside = TempDir::new().expect("outside");
            let secret = outside.path().join("outside_secret.txt");
            fs::write(&secret, b"nope").unwrap();
            std::os::unix::fs::symlink(&secret, vault.path().join("symlink_escape.txt")).unwrap();
            let sym_req = Request::builder()
                .uri("locker-asset://localhost/symlink_escape.txt")
                .body(Vec::new())
                .unwrap();
            let sym_resp = handle_locker_asset_request(vault.path(), sym_req);
            assert_eq!(sym_resp.status(), StatusCode::FORBIDDEN);
        }
    }

    #[test]
    fn protocol_blocks_internal_db_and_tmp_and_enforces_cors_csp_and_nosniff() {
        let vault = TempDir::new().expect("vault");

        atomic_write_bytes(&vault.path().join(".locker/locker.db"), b"SQLite format 3").unwrap();
        atomic_write_bytes(&vault.path().join(".locker/locker.db-wal"), b"wal").unwrap();
        atomic_write_bytes(&vault.path().join(".locker/tmp/stage.pdf"), b"%PDF-1.4").unwrap();
        atomic_write_bytes(
            &vault.path().join(".locker/notebook-packs/pack1/README.txt"),
            b"pack",
        )
        .unwrap();
        atomic_write_bytes(
            &vault.path().join(".locker/blobs/res-1/diagram.png"),
            b"\x89PNG\r\n\x1a\n",
        )
        .unwrap();
        atomic_write_bytes(
            &vault
                .path()
                .join(".locker/snapshots/pages/101/syllabus.html"),
            b"<html><body><h1>Syllabus</h1></body></html>",
        )
        .unwrap();
        atomic_write_bytes(
            &vault.path().join("assets/diagram.svg"),
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>",
        )
        .unwrap();
        atomic_write_bytes(&vault.path().join("code/helper.js"), b"console.log('hi');").unwrap();
        atomic_write_bytes(
            &vault.path().join("code/module.mjs"),
            b"export const x = 1;",
        )
        .unwrap();

        // 1. Internal `.locker/` paths outside blobs/ and snapshots/ are denied with 403
        for denied in [
            "locker-asset://localhost/.locker/locker.db",
            "locker-asset://localhost/.locker/locker.db-wal",
            "locker-asset://localhost/.locker/tmp/stage.pdf",
            "locker-asset://localhost/.locker/notebook-packs/pack1/README.txt",
            "http://locker-asset.localhost/.LOCKER/locker.db",
        ] {
            let req = Request::builder().uri(denied).body(Vec::new()).unwrap();
            let resp = handle_locker_asset_request(vault.path(), req);
            assert_eq!(
                resp.status(),
                StatusCode::FORBIDDEN,
                "expected 403 for {denied}"
            );
            assert_eq!(
                resp.headers().get(header::X_CONTENT_TYPE_OPTIONS).unwrap(),
                "nosniff"
            );
            assert!(resp
                .headers()
                .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .is_none());
        }

        // 1b. In-vault symlink pointing to `.locker/locker.db` is also denied with 403
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(
                vault.path().join(".locker/locker.db"),
                vault.path().join("sneaky.pdf"),
            )
            .unwrap();
            let req = Request::builder()
                .uri("locker-asset://localhost/sneaky.pdf")
                .body(Vec::new())
                .unwrap();
            let resp = handle_locker_asset_request(vault.path(), req);
            assert_eq!(resp.status(), StatusCode::FORBIDDEN);
        }

        // 2. `.locker/blobs/*` and `.locker/snapshots/*` remain accessible with strict headers
        let blob_req = Request::builder()
            .uri("locker-asset://localhost/.locker/blobs/res-1/diagram.png")
            .header(header::ORIGIN, "tauri://localhost")
            .body(Vec::new())
            .unwrap();
        let blob_resp = handle_locker_asset_request(vault.path(), blob_req);
        assert_eq!(blob_resp.status(), StatusCode::OK);
        assert_eq!(
            blob_resp
                .headers()
                .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .unwrap(),
            "tauri://localhost"
        );
        assert_eq!(
            blob_resp
                .headers()
                .get(header::X_CONTENT_TYPE_OPTIONS)
                .unwrap(),
            "nosniff"
        );
        assert!(blob_resp
            .headers()
            .get(header::CONTENT_SECURITY_POLICY)
            .is_none());

        // 3. HTML & SVG responses receive `Content-Security-Policy: sandbox`
        for uri in [
            "locker-asset://localhost/.locker/snapshots/pages/101/syllabus.html",
            "locker-asset://localhost/assets/diagram.svg",
        ] {
            let req = Request::builder()
                .uri(uri)
                .header(header::ORIGIN, "http://tauri.localhost")
                .body(Vec::new())
                .unwrap();
            let resp = handle_locker_asset_request(vault.path(), req);
            assert_eq!(resp.status(), StatusCode::OK);
            assert_eq!(
                resp.headers().get(header::CONTENT_SECURITY_POLICY).unwrap(),
                "sandbox"
            );
            assert_eq!(
                resp.headers().get(header::X_CONTENT_TYPE_OPTIONS).unwrap(),
                "nosniff"
            );
            assert_eq!(
                resp.headers()
                    .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                    .unwrap(),
                "http://tauri.localhost"
            );
        }

        // 4. `.js` and `.mjs` files are served as `text/plain; charset=utf-8`
        for uri in [
            "locker-asset://localhost/code/helper.js",
            "locker-asset://localhost/code/module.mjs",
        ] {
            let req = Request::builder().uri(uri).body(Vec::new()).unwrap();
            let resp = handle_locker_asset_request(vault.path(), req);
            assert_eq!(resp.status(), StatusCode::OK);
            assert_eq!(
                resp.headers().get(header::CONTENT_TYPE).unwrap(),
                "text/plain; charset=utf-8"
            );
            assert_eq!(
                resp.headers().get(header::X_CONTENT_TYPE_OPTIONS).unwrap(),
                "nosniff"
            );
        }

        // 5. Untrusted Origin never receives Access-Control-Allow-Origin (never `*`)
        for untrusted in [
            "https://evil.example",
            "null",
            "https://tauri.localhost.evil.com",
        ] {
            let req = Request::builder()
                .uri("locker-asset://localhost/.locker/blobs/res-1/diagram.png")
                .header(header::ORIGIN, untrusted)
                .body(Vec::new())
                .unwrap();
            let resp = handle_locker_asset_request(vault.path(), req);
            assert_eq!(resp.status(), StatusCode::OK);
            assert!(
                resp.headers()
                    .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                    .is_none(),
                "untrusted origin {untrusted} must not receive ACAO"
            );
            assert_eq!(resp.headers().get(header::VARY).unwrap(), "Origin");
        }
    }
}
