use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::error::{LockerError, LockerResult};
use crate::models::TextFileContent;

/// Maximum text file size loaded inline into the code/text reader (10 MiB).
const MAX_INLINE_TEXT_BYTES: u64 = 10 * 1024 * 1024;

/// Locker application bundle identifier used to recognize OS application data/config
/// directories containing sensitive credential files.
const LOCKER_APP_DIR_NAMES: &[&str] = &["io.github.dedding5351.locker"];

/// Resolves a filesystem path for prefix comparisons, canonicalizing either the full path
/// (if it exists) or its nearest existing ancestor and re-appending remaining components.
pub fn normalize_path_for_guard(path: &Path) -> PathBuf {
    if let Ok(canon) = fs::canonicalize(path) {
        return canon;
    }

    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(path)
    } else {
        path.to_path_buf()
    };

    let mut existing = abs.as_path();
    let mut suffix: Vec<std::ffi::OsString> = Vec::new();
    while !existing.exists() {
        if let Some(name) = existing.file_name() {
            suffix.push(name.to_os_string());
        } else {
            break;
        }
        match existing.parent() {
            Some(parent) => existing = parent,
            None => break,
        }
    }

    let mut base = fs::canonicalize(existing).unwrap_or_else(|_| existing.to_path_buf());
    for part in suffix.into_iter().rev() {
        base.push(part);
    }
    base
}

/// Returns `true` if `path` points to (or inside) an OS application data/config directory
/// or any explicitly protected directory (such as Locker's credential storage directory).
///
/// Paths inside `std::env::temp_dir()` are exempted from the generic OS app-data root check
/// so Windows temp directories (`AppData\Local\Temp`) continue to work normally while Locker's
/// own app-data/config directories remain strictly blocked.
pub fn is_in_os_app_data_dir(path: &Path, extra_protected_dirs: &[&Path]) -> bool {
    let norm = normalize_path_for_guard(path);

    for protected in extra_protected_dirs {
        let norm_protected = normalize_path_for_guard(protected);
        if norm == norm_protected || norm.starts_with(&norm_protected) {
            return true;
        }
    }

    let norm_temp = normalize_path_for_guard(&std::env::temp_dir());
    let in_temp_dir = norm == norm_temp || norm.starts_with(&norm_temp);

    let os_roots = [dirs::data_local_dir(), dirs::data_dir(), dirs::config_dir()];
    for root in os_roots.into_iter().flatten() {
        let norm_root = normalize_path_for_guard(&root);
        if norm == norm_root {
            return true;
        }
        for app_id in LOCKER_APP_DIR_NAMES {
            let locker_dir = norm_root.join(app_id);
            if norm == locker_dir || norm.starts_with(&locker_dir) {
                return true;
            }
        }
        if !in_temp_dir && norm.starts_with(&norm_root) {
            return true;
        }
    }

    false
}

/// Validates a user-supplied target directory path (such as a vault root or local notebook
/// pack destination), rejecting traversal (`..`), NUL bytes, filesystem roots (`/` or drive
/// roots), the user's home directory root (`~`), and OS application data/config directories.
pub fn validate_directory_target_path(
    raw_path: &Path,
    label: &str,
    extra_protected_dirs: &[&Path],
) -> LockerResult<PathBuf> {
    let raw_str = raw_path.to_string_lossy();
    if raw_str.trim().is_empty() || raw_str.contains('\0') {
        return Err(LockerError::invalid_input(format!(
            "{label} path is empty or invalid"
        )));
    }
    for comp in raw_path.components() {
        if matches!(comp, Component::ParentDir) {
            return Err(LockerError::canvas_forbidden(format!(
                "Path traversal (`..`) is not allowed in {label}"
            )));
        }
    }

    let norm = normalize_path_for_guard(raw_path);
    if norm.parent().is_none() {
        return Err(LockerError::canvas_forbidden(format!(
            "{label} cannot be the filesystem root directory"
        )));
    }

    if let Some(home) = dirs::home_dir() {
        let norm_home = normalize_path_for_guard(&home);
        if norm == norm_home {
            return Err(LockerError::canvas_forbidden(format!(
                "{label} cannot be your home directory root — choose a dedicated subfolder instead"
            )));
        }
    }

    if is_in_os_app_data_dir(&norm, extra_protected_dirs) {
        return Err(LockerError::canvas_forbidden(format!(
            "{label} cannot be inside the OS application data directory"
        )));
    }

    Ok(norm)
}

/// Reads a regular file into memory while enforcing a hard `max_bytes` upper bound both via
/// metadata and streaming `Read::take`, preventing memory exhaustion on oversized or growing files.
pub fn read_file_capped(path: &Path, max_bytes: u64, label: &str) -> LockerResult<Vec<u8>> {
    let meta = fs::metadata(path).map_err(|err| {
        LockerError::invalid_input(format!("Cannot access {label}: {}", path.display()))
            .with_details(err.to_string())
    })?;
    if !meta.is_file() {
        return Err(LockerError::invalid_input(format!(
            "`{}` is not a regular file",
            path.display()
        )));
    }
    if meta.len() > max_bytes {
        return Err(LockerError::invalid_input(format!(
            "{label} exceeds the {} MiB maximum size limit ({} bytes)",
            max_bytes / (1024 * 1024),
            meta.len()
        )));
    }

    let file = File::open(path)?;
    let mut buf = Vec::with_capacity(meta.len().min(8 * 1024 * 1024) as usize);
    let limit = max_bytes.saturating_add(1);
    file.take(limit).read_to_end(&mut buf)?;
    if buf.len() as u64 > max_bytes {
        return Err(LockerError::invalid_input(format!(
            "{label} exceeds the {} MiB maximum size limit",
            max_bytes / (1024 * 1024)
        )));
    }
    Ok(buf)
}

/// Computes the lowercase hex SHA-256 digest of a byte slice.
pub fn sha256_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// Streams a file from disk in 64 KiB chunks and returns its lowercase hex SHA-256 digest.
pub fn sha256_file(path: &Path) -> LockerResult<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Atomically writes `bytes` to `path` via a sibling `.locker-tmp-<uuid>` file + rename,
/// returning the lowercase hex SHA-256 digest of the written content.
pub fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> LockerResult<String> {
    let parent = path.parent().ok_or_else(|| {
        LockerError::vault_io(format!(
            "Target path has no parent directory: {}",
            path.display()
        ))
    })?;
    fs::create_dir_all(parent)?;

    let tmp_name = format!(".locker-tmp-{}", Uuid::new_v4());
    let tmp_path = parent.join(tmp_name);

    let write_res = (|| -> std::io::Result<()> {
        let mut f = File::create(&tmp_path)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err.into());
    }

    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err.into());
    }

    Ok(sha256_bytes(bytes))
}

/// Atomically writes UTF-8 text to `path`, returning its lowercase hex SHA-256 digest.
pub fn atomic_write_str(path: &Path, content: &str) -> LockerResult<String> {
    atomic_write_bytes(path, content.as_bytes())
}

/// Resolves a vault-relative path safely inside `vault_root`.
///
/// Enforces strict sandbox containment:
/// - Rejects empty paths, NUL bytes, leading `/` or Windows drive prefixes, and any `..` traversal
/// - Canonicalizes `vault_root` and the target (or its nearest existing ancestor)
/// - Rejects symlinks or resolved paths that escape `canonical(vault_root)` with `LockerError::CanvasForbidden`
pub fn resolve_vault_path(vault_root: &Path, rel_path: &str) -> LockerResult<PathBuf> {
    if rel_path.is_empty() || rel_path.contains('\0') {
        return Err(LockerError::canvas_forbidden("Invalid or empty vault path"));
    }

    let normalized = rel_path.replace('\\', "/");
    if normalized.starts_with('/') {
        return Err(LockerError::canvas_forbidden(
            "Absolute paths are not allowed inside the vault",
        ));
    }

    let mut clean_components = Vec::new();
    for comp in Path::new(&normalized).components() {
        match comp {
            Component::Normal(part) => clean_components.push(part.to_os_string()),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(LockerError::canvas_forbidden(
                    "Path traversal outside the vault is forbidden",
                ));
            }
        }
    }

    if clean_components.is_empty() {
        return Err(LockerError::canvas_forbidden(
            "Path must reference a file inside the vault",
        ));
    }

    let canonical_root = fs::canonicalize(vault_root).map_err(|e| {
        LockerError::vault_io("Vault root directory is inaccessible").with_details(e.to_string())
    })?;

    let mut candidate = canonical_root.clone();
    for part in &clean_components {
        candidate.push(part);
        // Check symlink metadata at every existing path component to prevent symlink escapes
        if let Ok(meta) = fs::symlink_metadata(&candidate) {
            if meta.file_type().is_symlink() {
                let resolved = fs::canonicalize(&candidate).map_err(|_| {
                    LockerError::canvas_forbidden("Symlink target outside vault or inaccessible")
                })?;
                if !resolved.starts_with(&canonical_root) {
                    return Err(LockerError::canvas_forbidden(
                        "Symlink escapes vault root directory",
                    ));
                }
            }
        }
    }

    if candidate.exists() {
        let canonical_target = fs::canonicalize(&candidate).map_err(|e| {
            LockerError::vault_io("Failed to canonicalize vault path").with_details(e.to_string())
        })?;
        if !canonical_target.starts_with(&canonical_root) {
            return Err(LockerError::canvas_forbidden(
                "Resolved path escapes vault root directory",
            ));
        }
        return Ok(canonical_target);
    }

    // Target does not exist yet — verify nearest existing ancestor is inside canonical_root
    let mut ancestor = candidate.as_path();
    while let Some(parent) = ancestor.parent() {
        if parent.exists() {
            let canonical_ancestor = fs::canonicalize(parent).map_err(|e| {
                LockerError::vault_io("Failed to canonicalize ancestor directory")
                    .with_details(e.to_string())
            })?;
            if !canonical_ancestor.starts_with(&canonical_root) {
                return Err(LockerError::canvas_forbidden(
                    "Target ancestor escapes vault root directory",
                ));
            }
            break;
        }
        ancestor = parent;
    }

    Ok(candidate)
}

/// Safely reads a UTF-8 text or code file inside `vault_root` and infers its language identifier.
pub fn read_text_file(vault_root: &Path, rel_path: &str) -> LockerResult<TextFileContent> {
    let resolved = resolve_vault_path(vault_root, rel_path)?;
    let meta = fs::metadata(&resolved).map_err(|e| {
        LockerError::vault_io(format!("File not found: {rel_path}")).with_details(e.to_string())
    })?;

    if !meta.is_file() {
        return Err(LockerError::invalid_input(format!(
            "Path is not a regular file: {rel_path}"
        )));
    }

    let size_bytes = meta.len();
    if size_bytes > MAX_INLINE_TEXT_BYTES {
        return Err(LockerError::invalid_input(format!(
            "File is too large for inline text preview ({size_bytes} bytes)"
        )));
    }

    let bytes = fs::read(&resolved)?;
    let content = String::from_utf8(bytes).map_err(|_| {
        LockerError::invalid_input(format!(
            "File `{rel_path}` is binary or not valid UTF-8 text"
        ))
    })?;

    let language = detect_language_from_path(&resolved).map(str::to_string);

    Ok(TextFileContent {
        content,
        language,
        size_bytes,
    })
}

/// Infers a syntax-highlighting language identifier from a file extension.
pub fn detect_language_from_path(path: &Path) -> Option<&'static str> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())?
        .to_ascii_lowercase();
    let lang = match ext.as_str() {
        "rs" => "rust",
        "py" | "pyw" => "python",
        "c" | "h" => "c",
        "cpp" | "cc" | "cxx" | "hpp" | "hh" => "cpp",
        "ts" | "tsx" => "typescript",
        "js" | "jsx" | "mjs" | "cjs" => "javascript",
        "java" => "java",
        "kt" | "kts" => "kotlin",
        "go" => "go",
        "rb" => "ruby",
        "php" => "php",
        "swift" => "swift",
        "cs" => "csharp",
        "sh" | "bash" | "zsh" => "bash",
        "sql" => "sql",
        "r" => "r",
        "m" => "matlab",
        "jl" => "julia",
        "json" | "ipynb" => "json",
        "yaml" | "yml" => "yaml",
        "toml" => "toml",
        "xml" | "svg" => "xml",
        "html" | "htm" => "html",
        "css" => "css",
        "scss" => "scss",
        "md" | "markdown" => "markdown",
        "csv" => "csv",
        "tsv" => "tsv",
        "tex" | "latex" => "latex",
        "txt" | "log" => "plaintext",
        _ => return None,
    };
    Some(lang)
}

/// Prunes empty directories starting from `candidate_dirs` upward toward `vault_root`.
/// Never removes `vault_root` itself or `.locker` (or anything inside `.locker`).
pub fn prune_empty_dirs(vault_root: &Path, candidate_dirs: &[PathBuf]) -> LockerResult<usize> {
    let canonical_root = fs::canonicalize(vault_root)?;
    let locker_internal = canonical_root.join(".locker");

    // Collect every unique ancestor directory up to (but excluding) canonical_root
    let mut dirs_to_check: HashSet<PathBuf> = HashSet::new();
    for dir in candidate_dirs {
        let Ok(canon) = fs::canonicalize(dir) else {
            continue;
        };
        let mut cursor = canon.as_path();
        while cursor != canonical_root && cursor.starts_with(&canonical_root) {
            if cursor == locker_internal || cursor.starts_with(&locker_internal) {
                break;
            }
            dirs_to_check.insert(cursor.to_path_buf());
            match cursor.parent() {
                Some(p) => cursor = p,
                None => break,
            }
        }
    }

    // Sort deepest paths first so children are removed before parents
    let mut ordered: Vec<PathBuf> = dirs_to_check.into_iter().collect();
    ordered.sort_by(|a, b| {
        b.components()
            .count()
            .cmp(&a.components().count())
            .then_with(|| b.cmp(a))
    });

    let mut pruned = 0usize;
    for dir in ordered {
        if !dir.is_dir() {
            continue;
        }
        let is_empty = fs::read_dir(&dir)
            .map(|mut rd| rd.next().is_none())
            .unwrap_or(false);
        if is_empty && fs::remove_dir(&dir).is_ok() {
            pruned += 1;
        }
    }

    Ok(pruned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::LockerErrorCode;
    use tempfile::TempDir;

    #[test]
    fn atomic_write_and_sha256_roundtrip() {
        let tmp = TempDir::new().expect("temp dir");
        let target = tmp.path().join("nested/dir/notes.md");
        let hash = atomic_write_str(&target, "# Hello Locker\n").expect("atomic write");
        assert_eq!(hash, sha256_file(&target).expect("sha256 file"));
        assert_eq!(hash, sha256_bytes(b"# Hello Locker\n"));

        // Verify no leftover temp files in directory
        let entries: Vec<_> = fs::read_dir(target.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(entries, vec!["notes.md".to_string()]);
    }

    #[test]
    fn resolve_vault_path_blocks_traversal_and_symlink_escape() {
        let vault = TempDir::new().expect("vault dir");
        let outside = TempDir::new().expect("outside dir");
        let secret = outside.path().join("secret.txt");
        fs::write(&secret, "top secret").unwrap();

        let safe_file = vault.path().join("2025 Fall/code.py");
        atomic_write_str(&safe_file, "print('hi')\n").unwrap();

        assert!(resolve_vault_path(vault.path(), "2025 Fall/code.py").is_ok());

        // Traversal blocked
        let err = resolve_vault_path(vault.path(), "../../etc/passwd").unwrap_err();
        assert_eq!(err.code(), LockerErrorCode::CanvasForbidden);

        let abs_err = resolve_vault_path(vault.path(), "/etc/passwd").unwrap_err();
        assert_eq!(abs_err.code(), LockerErrorCode::CanvasForbidden);

        // Symlink escape blocked on Unix
        #[cfg(unix)]
        {
            let link = vault.path().join("escape.txt");
            std::os::unix::fs::symlink(&secret, &link).unwrap();
            let sym_err = resolve_vault_path(vault.path(), "escape.txt").unwrap_err();
            assert_eq!(sym_err.code(), LockerErrorCode::CanvasForbidden);
        }

        // Text reader detects language
        let text = read_text_file(vault.path(), "2025 Fall/code.py").expect("read text");
        assert_eq!(text.language.as_deref(), Some("python"));
        assert_eq!(text.content, "print('hi')\n");
    }

    #[test]
    fn prune_empty_dirs_preserves_root_and_locker_internal() {
        let vault = TempDir::new().expect("vault dir");
        let empty_nested = vault.path().join("2025 Fall/CS 101/Modules/Empty");
        let locker_empty = vault.path().join(".locker/blobs/empty");
        fs::create_dir_all(&empty_nested).unwrap();
        fs::create_dir_all(&locker_empty).unwrap();

        let pruned =
            prune_empty_dirs(vault.path(), &[empty_nested, locker_empty.clone()]).expect("prune");
        assert_eq!(pruned, 4);
        assert!(vault.path().exists());
        assert!(!vault.path().join("2025 Fall").exists());
        assert!(locker_empty.exists());
    }
}
