#!/bin/sh
# Locker macOS Installer
# https://github.com/dedding5351/locker
#
# Installs Locker for macOS (Apple Silicon or Intel) from GitHub Releases,
# verifies the SHA-256 checksum against SHA256SUMS.txt, and installs cleanly
# without browser quarantine flags or sudo.
#
# Optional environment variables:
#   LOCKER_VERSION      Pin a specific release tag (e.g. v0.1.3)
#   LOCKER_INSTALL_DIR  Override destination folder (e.g. /tmp/locker-test)
#   LOCKER_NO_LAUNCH=1  Do not launch Locker after installing

set -eu

REPO="${LOCKER_REPO:-dedding5351/locker}"
RELEASES_URL="https://github.com/${REPO}/releases"

TMP_DIR=""
MOUNT_DIR=""
STAGED_APP=""

say() {
  printf '%s\n' "$*"
}

info() {
  printf '==> %s\n' "$*"
}

warn() {
  printf 'Warning: %s\n' "$*" >&2
}

fail() {
  printf 'Error: %s\n' "$*" >&2
  exit 1
}

cleanup() {
  if [ -n "$MOUNT_DIR" ] && [ -d "$MOUNT_DIR" ]; then
    hdiutil detach "$MOUNT_DIR" -quiet >/dev/null 2>&1 \
      || hdiutil detach "$MOUNT_DIR" -force -quiet >/dev/null 2>&1 \
      || true
    MOUNT_DIR=""
  fi
  if [ -n "$STAGED_APP" ] && [ -e "$STAGED_APP" ]; then
    rm -rf "$STAGED_APP" >/dev/null 2>&1 || true
    STAGED_APP=""
  fi
  if [ -n "$TMP_DIR" ] && [ -d "$TMP_DIR" ]; then
    rm -rf "$TMP_DIR" >/dev/null 2>&1 || true
    TMP_DIR=""
  fi
}

trap cleanup EXIT INT TERM

require_cmd() {
  command -v "$1" >/dev/null 2>&1 || fail "Required macOS tool not found: $1"
}

resolve_latest_tag() {
  if [ -n "${LOCKER_VERSION:-}" ]; then
    case "$LOCKER_VERSION" in
      v*|V*) printf '%s\n' "$LOCKER_VERSION" ;;
      *) printf 'v%s\n' "$LOCKER_VERSION" ;;
    esac
    return 0
  fi

  # 1. Fast path: follow the /releases/latest redirect header (zero GitHub API rate-limit usage).
  redirect_url="$(curl -fsS -o /dev/null -w '%{redirect_url}' "https://github.com/${REPO}/releases/latest" 2>/dev/null || true)"
  case "$redirect_url" in
    */releases/tag/*)
      tag="${redirect_url##*/releases/tag/}"
      tag="${tag%%[?#]*}"
      tag="$(printf '%s' "$tag" | tr -d '\r\n')"
      if [ -n "$tag" ]; then
        printf '%s\n' "$tag"
        return 0
      fi
      ;;
  esac

  # 2. Fallback: query GitHub Releases API for the newest non-draft release
  #    (handles repositories that currently publish only pre-releases).
  api_file="${TMP_DIR}/releases.json"
  if ! curl -fsSL -H "Accept: application/vnd.github+json" \
    "https://api.github.com/repos/${REPO}/releases?per_page=10" -o "$api_file" 2>/dev/null; then
    fail "Could not reach GitHub Releases. Check your internet connection or download from ${RELEASES_URL}"
  fi

  tag="$(awk '
    BEGIN { tag = ""; first_tag = ""; found = 0 }
    {
      line = $0
      while (match(line, /"(tag_name|draft)"[[:space:]]*:[[:space:]]*("[^"]*"|true|false)/)) {
        tok = substr(line, RSTART, RLENGTH)
        line = substr(line, RSTART + RLENGTH)
        if (tok ~ /^"tag_name"/) {
          val = tok
          sub(/^"tag_name"[[:space:]]*:[[:space:]]*"/, "", val)
          sub(/"$/, "", val)
          tag = val
          if (first_tag == "") {
            first_tag = val
          }
        } else if (tok ~ /^"draft"/) {
          if (tok ~ /false$/ && tag != "") {
            print tag
            found = 1
            exit 0
          }
          tag = ""
        }
      }
    }
    END {
      if (!found) {
        if (tag != "") {
          print tag
        } else if (first_tag != "") {
          print first_tag
        }
      }
    }
  ' "$api_file")"

  [ -n "$tag" ] || fail "Could not determine the latest Locker release. Download directly from ${RELEASES_URL}"
  printf '%s\n' "$tag"
}

select_asset_from_checksums() {
  checksums_file="$1"
  arch_tag="$2"

  awk -v arch="$arch_tag" '
    /^[[:space:]]*$/ || /^[[:space:]]*#/ { next }
    {
      hash = tolower($1)
      if (hash !~ /^[0-9a-f]{64}$/) { next }

      # Extract filename after the hash and whitespace (supports binary "*" and "./" prefixes).
      file = $0
      sub(/^[[:space:]]*[0-9A-Fa-f]{64}[[:space:]]+\*?(\.\/)?/, "", file)
      sub(/\r$/, "", file)

      # Ignore anything with directory traversal or unexpected path separators.
      if (file == "" || index(file, "/") > 0 || index(file, "..") > 0) { next }

      lower = tolower(file)
      if (arch == "aarch64") {
        if (lower ~ /_(aarch64|arm64)\.app\.tar\.gz$/) {
          if (tar_file == "") { tar_file = file; tar_hash = hash }
        } else if (lower ~ /_(aarch64|arm64)\.dmg$/) {
          if (dmg_file == "") { dmg_file = file; dmg_hash = hash }
        }
      } else if (arch == "x64") {
        if (lower ~ /_(x64|x86_64)\.app\.tar\.gz$/) {
          if (tar_file == "") { tar_file = file; tar_hash = hash }
        } else if (lower ~ /_(x64|x86_64)\.dmg$/) {
          if (dmg_file == "") { dmg_file = file; dmg_hash = hash }
        }
      }
    }
    END {
      if (tar_file != "") {
        printf "%s\t%s\ttar\n", tar_hash, tar_file
      } else if (dmg_file != "") {
        printf "%s\t%s\tdmg\n", dmg_hash, dmg_file
      }
    }
  ' "$checksums_file"
}

find_app_bundle() {
  search_dir="$1"
  if [ -d "${search_dir}/Locker.app" ]; then
    printf '%s\n' "${search_dir}/Locker.app"
    return 0
  fi
  for candidate in "${search_dir}"/*.app; do
    if [ -d "$candidate" ]; then
      printf '%s\n' "$candidate"
      return 0
    fi
  done
  return 1
}

quit_running_locker() {
  if ! pgrep -x "Locker" >/dev/null 2>&1; then
    return 0
  fi

  info "Closing running Locker app..."
  osascript -e 'tell application "Locker" to quit' >/dev/null 2>&1 || true

  waited=0
  while [ "$waited" -lt 8 ]; do
    if ! pgrep -x "Locker" >/dev/null 2>&1; then
      return 0
    fi
    sleep 1
    waited=$((waited + 1))
  done

  fail "Locker is still running. Please quit Locker (Command+Q) and run this installer again."
}

main() {
  os_name="$(uname -s 2>/dev/null || echo unknown)"
  if [ "$os_name" != "Darwin" ]; then
    say "This one-line installer is for macOS."
    say "For Windows and Linux installers, download Locker from:"
    say "  ${RELEASES_URL}"
    exit 1
  fi

  require_cmd curl
  require_cmd shasum
  require_cmd tar
  require_cmd hdiutil
  require_cmd ditto
  require_cmd xattr
  require_cmd awk
  require_cmd mktemp

  raw_arch="$(uname -m 2>/dev/null || echo unknown)"
  if [ "$raw_arch" = "x86_64" ]; then
    if [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || echo 0)" = "1" ]; then
      raw_arch="arm64"
    fi
  fi

  case "$raw_arch" in
    arm64|aarch64)
      arch_tag="aarch64"
      arch_label="Apple Silicon (arm64)"
      ;;
    x86_64)
      arch_tag="x64"
      arch_label="Intel (x86_64)"
      ;;
    *)
      fail "Unsupported Mac architecture: ${raw_arch}. Download manually from ${RELEASES_URL}"
      ;;
  esac

  TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/locker-install.XXXXXX")"

  info "Detecting Mac (${arch_label}) and checking latest Locker release..."
  tag="$(resolve_latest_tag)"
  case "$tag" in
    */*|*..*|*[[:space:]]*)
      fail "Invalid release tag: ${tag}"
      ;;
  esac

  download_base="https://github.com/${REPO}/releases/download/${tag}"
  checksums_file="${TMP_DIR}/SHA256SUMS.txt"

  info "Fetching release checksums for Locker ${tag}..."
  if ! curl -fsSL "${download_base}/SHA256SUMS.txt" -o "$checksums_file"; then
    fail "Could not download SHA256SUMS.txt for ${tag}. Check ${RELEASES_URL}"
  fi

  selected="$(select_asset_from_checksums "$checksums_file" "$arch_tag")"
  [ -n "$selected" ] || fail "No macOS (${arch_label}) installer found in SHA256SUMS.txt for ${tag}."

  expected_sha="$(printf '%s' "$selected" | awk -F '\t' '{print $1}')"
  asset_name="$(printf '%s' "$selected" | awk -F '\t' '{print $2}')"
  asset_kind="$(printf '%s' "$selected" | awk -F '\t' '{print $3}')"
  asset_path="${TMP_DIR}/${asset_name}"

  info "Downloading ${asset_name}..."
  if [ -t 2 ]; then
    curl -fL --progress-bar "${download_base}/${asset_name}" -o "$asset_path" \
      || fail "Download failed for ${asset_name}. Try again or download from ${RELEASES_URL}"
  else
    curl -fsSL "${download_base}/${asset_name}" -o "$asset_path" \
      || fail "Download failed for ${asset_name}. Try again or download from ${RELEASES_URL}"
  fi

  info "Verifying SHA-256 integrity..."
  actual_sha="$(shasum -a 256 "$asset_path" | awk '{print tolower($1)}')"
  if [ "$actual_sha" != "$expected_sha" ]; then
    fail "SHA-256 verification failed for ${asset_name} (expected ${expected_sha}, got ${actual_sha}). Installation aborted."
  fi

  is_custom_dir=0
  if [ -n "${LOCKER_INSTALL_DIR:-}" ]; then
    install_dir="$LOCKER_INSTALL_DIR"
    is_custom_dir=1
    mkdir -p "$install_dir"
  elif [ -d "/Applications" ] && [ -w "/Applications" ]; then
    install_dir="/Applications"
  else
    install_dir="${HOME}/Applications"
    mkdir -p "$install_dir"
  fi

  target_app="${install_dir}/Locker.app"
  was_upgrade=0
  if [ -d "$target_app" ]; then
    was_upgrade=1
  fi

  if [ "$is_custom_dir" -eq 0 ]; then
    quit_running_locker
  fi

  STAGED_APP="${install_dir}/.Locker.app.new.$$"
  rm -rf "$STAGED_APP"

  info "Installing Locker ${tag} to ${target_app}..."
  if [ "$asset_kind" = "tar" ]; then
    extract_dir="${TMP_DIR}/extract"
    mkdir -p "$extract_dir"
    tar -xzf "$asset_path" -C "$extract_dir"
    src_app="$(find_app_bundle "$extract_dir")" || fail "Could not find Locker.app inside ${asset_name}."
    ditto "$src_app" "$STAGED_APP"
  else
    MOUNT_DIR="${TMP_DIR}/dmg-mount"
    mkdir -p "$MOUNT_DIR"
    hdiutil attach -nobrowse -quiet -readonly -mountpoint "$MOUNT_DIR" "$asset_path" \
      || fail "Could not mount ${asset_name}."
    src_app="$(find_app_bundle "$MOUNT_DIR")" || fail "Could not find Locker.app inside ${asset_name}."
    ditto "$src_app" "$STAGED_APP"
    hdiutil detach "$MOUNT_DIR" -quiet >/dev/null 2>&1 \
      || hdiutil detach "$MOUNT_DIR" -force -quiet >/dev/null 2>&1 \
      || true
    MOUNT_DIR=""
  fi

  # Remove any stray quarantine attributes before swapping into place.
  xattr -dr com.apple.quarantine "$STAGED_APP" >/dev/null 2>&1 || true

  # Atomically replace any existing Locker.app while keeping a rollback backup on failure.
  if [ -e "$target_app" ]; then
    backup_app="${install_dir}/.Locker.app.old.$$"
    rm -rf "$backup_app"
    mv "$target_app" "$backup_app"
    if ! mv "$STAGED_APP" "$target_app"; then
      mv "$backup_app" "$target_app" >/dev/null 2>&1 || true
      fail "Could not replace existing Locker.app in ${install_dir}."
    fi
    STAGED_APP=""
    rm -rf "$backup_app" >/dev/null 2>&1 || true
  else
    mv "$STAGED_APP" "$target_app"
    STAGED_APP=""
  fi

  xattr -dr com.apple.quarantine "$target_app" >/dev/null 2>&1 || true

  say ""
  say "Locker ${tag} installed to ${target_app}"
  say "Your local vault and files in ~/Documents/Locker are untouched."
  if [ "$was_upgrade" -eq 1 ]; then
    say "Note: After updating, macOS Keychain may ask once to allow access to your saved logins — click Always Allow."
  fi

  if [ "${LOCKER_NO_LAUNCH:-0}" != "1" ]; then
    say "Opening Locker..."
    open "$target_app"
  fi
}

main "$@"
