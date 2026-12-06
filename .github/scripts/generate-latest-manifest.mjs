#!/usr/bin/env node

/**
 * Generates Locker's static `latest.json` release manifest (and optional
 * Tauri v2 `updater.json` Ed25519 updater manifest) from downloaded
 * GitHub Release installer assets, `.sig` files, `SHA256SUMS.txt`, and `CHANGELOG.md`.
 *
 * Zero external dependencies — runs directly on Node.js 22+.
 */

import { createHash } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

const DEFAULT_REPO = "dedding5351/locker";

/**
 * Ordered platform asset classifiers. Lower `priority` becomes the primary
 * download for a platform; remaining matched formats are placed in `alternates`.
 * If a higher-priority asset is missing, the next available asset is promoted.
 */
const PLATFORM_RULES = [
  {
    platform: "darwin-aarch64",
    priority: 0,
    format: "dmg",
    label: "macOS Installer (.dmg)",
    pattern: /_(?:aarch64|arm64)\.dmg$/i,
  },
  {
    platform: "darwin-x86_64",
    priority: 0,
    format: "dmg",
    label: "macOS Installer (.dmg)",
    pattern: /_(?:x64|x86_64)\.dmg$/i,
  },
  {
    platform: "windows-x86_64",
    priority: 0,
    format: "nsis",
    label: "Windows Installer (.exe)",
    pattern: /_(?:x64|x86_64)-setup\.exe$/i,
  },
  {
    platform: "windows-x86_64",
    priority: 1,
    format: "msi",
    label: "Windows MSI Installer (.msi)",
    pattern: /_(?:x64|x86_64)(?:_[a-z]{2}-[A-Z]{2})?\.msi$/i,
  },
  {
    platform: "linux-x86_64",
    priority: 0,
    format: "appimage",
    label: "Linux AppImage",
    pattern: /_(?:amd64|x86_64)\.AppImage$/i,
  },
  {
    platform: "linux-x86_64",
    priority: 1,
    format: "deb",
    label: "Debian / Ubuntu (.deb)",
    pattern: /_(?:amd64|x86_64)\.deb$/i,
  },
  {
    platform: "linux-x86_64",
    priority: 2,
    format: "rpm",
    label: "Fedora / RPM (.rpm)",
    pattern: /[._-](?:x86_64|amd64)\.rpm$/i,
  },
];

const PLATFORM_ORDER = [
  "darwin-aarch64",
  "darwin-x86_64",
  "windows-x86_64",
  "linux-x86_64",
];

/**
 * Ordered Tauri v2 updater artifact classifiers. Each matched artifact must
 * have a companion `<filename>.sig` file in `assetsDir` containing its
 * minisign/Ed25519 signature to be included in `updater.json`.
 */
const UPDATER_PLATFORM_RULES = [
  {
    platform: "darwin-aarch64",
    priority: 0,
    pattern: /_(?:aarch64|arm64)\.app\.tar\.gz$/i,
  },
  {
    platform: "darwin-x86_64",
    priority: 0,
    pattern: /_(?:x64|x86_64)\.app\.tar\.gz$/i,
  },
  {
    platform: "windows-x86_64",
    priority: 0,
    pattern: /_(?:x64|x86_64)-setup\.exe$/i,
  },
  {
    platform: "windows-x86_64",
    priority: 1,
    pattern: /_(?:x64|x86_64)(?:_[a-z]{2}-[A-Z]{2})?\.msi$/i,
  },
  {
    platform: "linux-x86_64",
    priority: 0,
    pattern: /_(?:amd64|x86_64)\.AppImage$/i,
  },
  {
    platform: "linux-x86_64",
    priority: 1,
    pattern: /_(?:amd64|x86_64)\.AppImage\.tar\.gz$/i,
  },
];

function escapeRegExp(value) {
  return value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

/**
 * Normalizes a release tag (e.g. `v0.2.0` or `0.2.0`) into `{ tagName, version }`.
 */
export function normalizeTagAndVersion(rawTag) {
  const tagName = String(rawTag ?? "").trim();
  if (!tagName) {
    throw new Error("Missing required release tag (--tag or GITHUB_REF_NAME).");
  }
  const version = tagName.replace(/^[vV]/, "");
  if (!version) {
    throw new Error(`Invalid release tag: "${tagName}"`);
  }
  return { tagName, version };
}

/**
 * Classifies an installer filename into a platform entry descriptor, or returns
 * `null` for non-installer release files (e.g. LICENSE, SHA256SUMS.txt, .sig).
 */
export function classifyAsset(filename) {
  const base = path.basename(filename);
  for (const rule of PLATFORM_RULES) {
    if (rule.pattern.test(base)) {
      return {
        platform: rule.platform,
        priority: rule.priority,
        format: rule.format,
        label: rule.label,
      };
    }
  }
  return null;
}

/**
 * Classifies a Tauri v2 updater bundle filename into a platform target and
 * priority, or returns `null` for non-updater files (including `.sig` files).
 */
export function classifyUpdaterAsset(filename) {
  const base = path.basename(filename);
  for (const rule of UPDATER_PLATFORM_RULES) {
    if (rule.pattern.test(base)) {
      return {
        platform: rule.platform,
        priority: rule.priority,
      };
    }
  }
  return null;
}

/**
 * Parses `sha256sum` output (`<64-hex>  <filename>` or `<64-hex> *<filename>`)
 * into a `Map<filename, lowercaseSha256>`.
 */
export function parseSha256Sums(content) {
  const map = new Map();
  if (!content) {
    return map;
  }
  for (const rawLine of content.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line || line.startsWith("#")) {
      continue;
    }
    const match = line.match(/^([a-fA-F0-9]{64})\s+\*?(.+)$/);
    if (!match) {
      continue;
    }
    const hash = match[1].toLowerCase();
    const rawFile = match[2].trim().replace(/^\.\//, "");
    const basename = path.basename(rawFile);
    map.set(rawFile, hash);
    map.set(basename, hash);
  }
  return map;
}

/**
 * Computes the SHA-256 hex digest of a file on disk (fallback if an asset is
 * missing from `SHA256SUMS.txt`).
 */
export function computeFileSha256(filePath) {
  const hash = createHash("sha256");
  hash.update(fs.readFileSync(filePath));
  return hash.digest("hex");
}

/**
 * Extracts release notes for `version` from a Keep-a-Changelog Markdown file,
 * matching headings like `## [0.2.0] - 2026-12-03`, `## v0.2.0`, or `## 0.2.0`.
 * Strips trailing Markdown reference link definitions and falls back cleanly
 * when no matching section is present.
 */
export function extractChangelogNotes(changelogContent, version) {
  const fallback = `Release notes for Locker v${version} are available in CHANGELOG.md on GitHub.`;
  if (!changelogContent || !version) {
    return fallback;
  }

  const cleanVersion = version.replace(/^[vV]/, "");
  const escaped = escapeRegExp(cleanVersion);
  const headingPattern = new RegExp(
    `^##\\s+(?:\\[v?${escaped}\\](?:\\s|$)|v?${escaped}(?:\\s|$))`,
    "i",
  );

  const lines = changelogContent.split(/\r?\n/);
  let startIndex = -1;

  for (let i = 0; i < lines.length; i += 1) {
    if (headingPattern.test(lines[i].trim())) {
      startIndex = i + 1;
      break;
    }
  }

  if (startIndex === -1) {
    return fallback;
  }

  const collected = [];
  for (let i = startIndex; i < lines.length; i += 1) {
    if (/^##\s+/.test(lines[i])) {
      break;
    }
    collected.push(lines[i]);
  }

  // Trim leading/trailing blank lines, trailing reference-style link definitions
  // (e.g. `[0.1.0]: https://github.com/...`), and trailing section dividers.
  while (collected.length > 0 && collected[0].trim() === "") {
    collected.shift();
  }
  while (collected.length > 0) {
    const tail = collected[collected.length - 1].trim();
    if (
      tail === "" ||
      /^\[[^\]]+\]:\s+\S+/.test(tail) ||
      /^-{3,}$/.test(tail)
    ) {
      collected.pop();
    } else {
      break;
    }
  }

  const body = collected.join("\n").trim();
  return body || fallback;
}

/**
 * Builds the Tauri v2 `updater.json` manifest object by pairing updater bundles
 * (`.app.tar.gz`, `-setup.exe`, `.AppImage`) with their companion `.sig` files.
 */
export function buildUpdaterManifest({
  tag,
  repo = DEFAULT_REPO,
  assetsDir,
  changelogContent = "",
  pubDate,
}) {
  const { tagName, version } = normalizeTagAndVersion(tag);
  const cleanRepo = String(repo || DEFAULT_REPO)
    .trim()
    .replace(/^\/+|\/+$/g, "");
  const encodedTag = encodeURIComponent(tagName);
  const downloadBase = `https://github.com/${cleanRepo}/releases/download/${encodedTag}`;

  const grouped = new Map();

  if (assetsDir && fs.existsSync(assetsDir)) {
    const entries = fs.readdirSync(assetsDir, { withFileTypes: true });
    for (const entry of entries) {
      if (!entry.isFile()) {
        continue;
      }
      const filename = entry.name;
      const classification = classifyUpdaterAsset(filename);
      if (!classification) {
        continue;
      }

      const sigPath = path.join(assetsDir, `${filename}.sig`);
      if (!fs.existsSync(sigPath) || !fs.statSync(sigPath).isFile()) {
        continue;
      }

      const signature = fs.readFileSync(sigPath, "utf8").trim();
      if (!signature) {
        continue;
      }

      const bucket = grouped.get(classification.platform) ?? [];
      bucket.push({
        priority: classification.priority,
        filename,
        url: `${downloadBase}/${encodeURIComponent(filename)}`,
        signature,
      });
      grouped.set(classification.platform, bucket);
    }
  }

  const platforms = {};
  for (const platformKey of PLATFORM_ORDER) {
    const candidates = grouped.get(platformKey);
    if (!candidates || candidates.length === 0) {
      continue;
    }

    candidates.sort(
      (a, b) => a.priority - b.priority || a.filename.localeCompare(b.filename),
    );

    const [primary] = candidates;
    platforms[platformKey] = {
      url: primary.url,
      signature: primary.signature,
    };
  }

  const resolvedPubDate =
    pubDate ?? new Date().toISOString().replace(/\.\d{3}Z$/, "Z");

  return {
    version,
    notes: extractChangelogNotes(changelogContent, version),
    pub_date: resolvedPubDate,
    platforms,
  };
}

/**
 * Builds the `latest.json` manifest object from a directory of release assets.
 */
export function buildManifest({
  tag,
  repo = DEFAULT_REPO,
  assetsDir,
  checksumsContent = "",
  hasChecksumsFile = true,
  hasUpdaterManifest,
  changelogContent = "",
  pubDate,
  isSigned = false,
  isPrerelease,
  name,
}) {
  const { tagName, version } = normalizeTagAndVersion(tag);
  const resolvedIsPrerelease =
    typeof isPrerelease === "boolean" ? isPrerelease : version.includes("-");
  const cleanRepo = String(repo || DEFAULT_REPO)
    .trim()
    .replace(/^\/+|\/+$/g, "");
  const encodedTag = encodeURIComponent(tagName);
  const downloadBase = `https://github.com/${cleanRepo}/releases/download/${encodedTag}`;
  const releaseUrl = `https://github.com/${cleanRepo}/releases/tag/${encodedTag}`;
  const checksumsUrl = hasChecksumsFile
    ? `${downloadBase}/SHA256SUMS.txt`
    : null;
  const resolvedHasUpdaterManifest =
    typeof hasUpdaterManifest === "boolean"
      ? hasUpdaterManifest
      : Object.keys(
          buildUpdaterManifest({
            tag: tagName,
            repo: cleanRepo,
            assetsDir,
            changelogContent,
            pubDate,
          }).platforms,
        ).length > 0;
  const updaterUrl = resolvedHasUpdaterManifest
    ? `${downloadBase}/updater.json`
    : null;

  const checksumMap = parseSha256Sums(checksumsContent);
  const grouped = new Map();

  if (assetsDir && fs.existsSync(assetsDir)) {
    const entries = fs.readdirSync(assetsDir, { withFileTypes: true });
    for (const entry of entries) {
      if (!entry.isFile()) {
        continue;
      }
      const filename = entry.name;
      const classification = classifyAsset(filename);
      if (!classification) {
        continue;
      }

      const fullPath = path.join(assetsDir, filename);
      const sizeBytes = fs.statSync(fullPath).size;
      const sha256 = checksumMap.get(filename) ?? computeFileSha256(fullPath);

      const assetRecord = {
        priority: classification.priority,
        url: `${downloadBase}/${encodeURIComponent(filename)}`,
        filename,
        label: classification.label,
        format: classification.format,
        sha256,
        sizeBytes,
      };

      const bucket = grouped.get(classification.platform) ?? [];
      bucket.push(assetRecord);
      grouped.set(classification.platform, bucket);
    }
  }

  const platforms = {};
  for (const platformKey of PLATFORM_ORDER) {
    const candidates = grouped.get(platformKey);
    if (!candidates || candidates.length === 0) {
      continue;
    }

    candidates.sort(
      (a, b) => a.priority - b.priority || a.filename.localeCompare(b.filename),
    );

    const [primary, ...rest] = candidates;
    platforms[platformKey] = {
      url: primary.url,
      filename: primary.filename,
      label: primary.label,
      format: primary.format,
      sha256: primary.sha256,
      sizeBytes: primary.sizeBytes,
      alternates: rest.map((alt) => ({
        url: alt.url,
        filename: alt.filename,
        label: alt.label,
        format: alt.format,
        sha256: alt.sha256,
        sizeBytes: alt.sizeBytes,
      })),
    };
  }

  const resolvedPubDate =
    pubDate ?? new Date().toISOString().replace(/\.\d{3}Z$/, "Z");

  return {
    schemaVersion: 1,
    version,
    tagName,
    name: name || `Locker v${version}`,
    pubDate: resolvedPubDate,
    notes: extractChangelogNotes(changelogContent, version),
    releaseUrl,
    checksumsUrl,
    updaterUrl,
    isSigned: Boolean(isSigned),
    isPrerelease: Boolean(resolvedIsPrerelease),
    platforms,
  };
}

/**
 * Reads inputs from disk, builds the manifest(s), and writes formatted JSON
 * to `outputPath` (and optionally `updaterOutputPath`).
 */
export function generateManifestFile({
  tag,
  repo = DEFAULT_REPO,
  assetsDir = "release-assets",
  checksumsPath = "SHA256SUMS.txt",
  changelogPath = "CHANGELOG.md",
  outputPath = "latest.json",
  updaterOutputPath,
  hasUpdaterManifest,
  pubDate,
  isSigned = false,
  isPrerelease,
  name,
}) {
  const hasChecksumsFile = Boolean(checksumsPath && fs.existsSync(checksumsPath));
  const checksumsContent = hasChecksumsFile
    ? fs.readFileSync(checksumsPath, "utf8")
    : "";
  const changelogContent =
    changelogPath && fs.existsSync(changelogPath)
      ? fs.readFileSync(changelogPath, "utf8")
      : "";
  const resolvedPubDate =
    pubDate ?? new Date().toISOString().replace(/\.\d{3}Z$/, "Z");

  const updaterManifest = buildUpdaterManifest({
    tag,
    repo,
    assetsDir,
    changelogContent,
    pubDate: resolvedPubDate,
  });
  const resolvedHasUpdaterManifest =
    typeof hasUpdaterManifest === "boolean"
      ? hasUpdaterManifest
      : Object.keys(updaterManifest.platforms).length > 0;

  const manifest = buildManifest({
    tag,
    repo,
    assetsDir,
    checksumsContent,
    hasChecksumsFile,
    hasUpdaterManifest: resolvedHasUpdaterManifest,
    changelogContent,
    pubDate: resolvedPubDate,
    isSigned,
    isPrerelease,
    name,
  });

  const resolvedOutput = path.resolve(outputPath);
  fs.mkdirSync(path.dirname(resolvedOutput), { recursive: true });
  fs.writeFileSync(
    resolvedOutput,
    `${JSON.stringify(manifest, null, 2)}\n`,
    "utf8",
  );

  if (updaterOutputPath) {
    const resolvedUpdaterOutput = path.resolve(updaterOutputPath);
    fs.mkdirSync(path.dirname(resolvedUpdaterOutput), { recursive: true });
    fs.writeFileSync(
      resolvedUpdaterOutput,
      `${JSON.stringify(updaterManifest, null, 2)}\n`,
      "utf8",
    );
  }

  return manifest;
}

function parseBoolFlag(value) {
  if (typeof value === "boolean") {
    return value;
  }
  const normalized = String(value ?? "").trim().toLowerCase();
  if (["1", "true", "yes"].includes(normalized)) {
    return true;
  }
  if (["0", "false", "no", ""].includes(normalized)) {
    return false;
  }
  throw new Error(`Invalid boolean value: "${value}"`);
}

function parseCliArgs(argv) {
  const options = {
    tag: process.env.GITHUB_REF_NAME || "",
    repo: process.env.GITHUB_REPOSITORY || DEFAULT_REPO,
    assetsDir: "release-assets",
    checksumsPath: "SHA256SUMS.txt",
    changelogPath: "CHANGELOG.md",
    outputPath: "latest.json",
    updaterOutputPath: undefined,
    pubDate: undefined,
    isSigned: parseBoolFlag(process.env.LOCKER_RELEASE_SIGNED || "false"),
    isPrerelease: process.env.LOCKER_RELEASE_PRERELEASE
      ? parseBoolFlag(process.env.LOCKER_RELEASE_PRERELEASE)
      : undefined,
    name: undefined,
  };

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    const next = () => {
      if (i + 1 >= argv.length) {
        throw new Error(`Missing value for flag ${arg}`);
      }
      i += 1;
      return argv[i];
    };

    switch (arg) {
      case "--tag":
        options.tag = next();
        break;
      case "--repo":
        options.repo = next();
        break;
      case "--assets-dir":
        options.assetsDir = next();
        break;
      case "--checksums":
        options.checksumsPath = next();
        break;
      case "--changelog":
        options.changelogPath = next();
        break;
      case "--output":
        options.outputPath = next();
        break;
      case "--updater-output":
        options.updaterOutputPath = next();
        break;
      case "--pub-date":
        options.pubDate = next();
        break;
      case "--signed":
        options.isSigned = parseBoolFlag(next());
        break;
      case "--prerelease":
        options.isPrerelease = parseBoolFlag(next());
        break;
      case "--name":
        options.name = next();
        break;
      case "--help":
      case "-h":
        console.log(
          [
            "Usage: node .github/scripts/generate-latest-manifest.mjs [options]",
            "",
            "Options:",
            "  --tag <tag>           Release git tag (default: $GITHUB_REF_NAME)",
            "  --repo <owner/repo>   GitHub repository (default: $GITHUB_REPOSITORY or dedding5351/locker)",
            "  --assets-dir <dir>    Directory of downloaded release assets (default: release-assets)",
            "  --checksums <file>    Path to SHA256SUMS.txt (default: SHA256SUMS.txt)",
            "  --changelog <file>    Path to CHANGELOG.md (default: CHANGELOG.md)",
            "  --output <file>         Output latest.json path (default: latest.json)",
            "  --updater-output <file> Optional output path for Tauri v2 updater.json",
            "  --pub-date <iso8601>  Override release publish timestamp (UTC ISO-8601)",
            "  --signed <bool>       Whether installers are code-signed (default: false)",
            "  --prerelease <bool>   Whether this release is a pre-release (default: inferred from tag)",
            "  --name <string>       Override release display name (default: Locker v<version>)",
          ].join("\n"),
        );
        process.exit(0);
        break;
      default:
        throw new Error(`Unknown argument: ${arg}`);
    }
  }

  return options;
}

const isMainModule =
  process.argv[1] &&
  import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href;

if (isMainModule) {
  try {
    const options = parseCliArgs(process.argv.slice(2));
    const manifest = generateManifestFile(options);
    const platformCount = Object.keys(manifest.platforms).length;
    console.error(
      `Generated ${options.outputPath} for ${manifest.tagName} (${platformCount} platform(s))`,
    );
    if (options.updaterOutputPath) {
      const updaterJson = JSON.parse(
        fs.readFileSync(path.resolve(options.updaterOutputPath), "utf8"),
      );
      const updaterPlatformCount = Object.keys(
        updaterJson.platforms ?? {},
      ).length;
      console.error(
        `Generated ${options.updaterOutputPath} for ${manifest.tagName} (${updaterPlatformCount} signed platform(s))`,
      );
    }
  } catch (error) {
    console.error(`generate-latest-manifest error: ${error.message}`);
    process.exit(1);
  }
}
