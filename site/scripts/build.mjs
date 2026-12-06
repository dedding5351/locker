#!/usr/bin/env node
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);

export const SITE_DIR = path.resolve(__dirname, "..");
export const ROOT_DIR = path.resolve(SITE_DIR, "..");
export const DIST_DIR = path.join(SITE_DIR, "dist");
export const DOCS_ASSETS_DIR = path.join(ROOT_DIR, "docs", "assets");
export const OPTIONAL_SITE_SUBDIRS = ["shared"];

const CORE_TOP_LEVEL_FILES = [
  "index.html",
  "styles.css",
  "app.js",
  "install.sh",
];

const OPTIONAL_TOP_LEVEL_EXTENSIONS = new Set([
  ".svg",
  ".json",
  ".ico",
  ".webmanifest",
  ".txt",
  ".xml",
  ".png",
  ".webp",
  ".woff2",
  ".woff",
]);

function formatBytes(bytes) {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

export function buildSite({ allowMissingUi = false, quiet = false } = {}) {
  fs.rmSync(DIST_DIR, { recursive: true, force: true });
  const distAssetsDir = path.join(DIST_DIR, "assets");
  fs.mkdirSync(distAssetsDir, { recursive: true });

  let copiedCount = 0;
  let totalBytes = 0;

  const copyIntoDist = (srcPath, relDest) => {
    const destPath = path.join(DIST_DIR, relDest);
    fs.mkdirSync(path.dirname(destPath), { recursive: true });
    fs.copyFileSync(srcPath, destPath);
    const stat = fs.statSync(destPath);
    copiedCount += 1;
    totalBytes += stat.size;
  };

  const copyDirectoryRecursive = (srcDir, relDestDir) => {
    const entries = fs.readdirSync(srcDir, { withFileTypes: true });
    entries.sort((a, b) => a.name.localeCompare(b.name));
    for (const entry of entries) {
      if (entry.name.startsWith(".")) continue;
      const fullSrc = path.join(srcDir, entry.name);
      const relTarget = path.join(relDestDir, entry.name);
      if (entry.isDirectory()) {
        copyDirectoryRecursive(fullSrc, relTarget);
      } else if (entry.isFile()) {
        copyIntoDist(fullSrc, relTarget);
      }
    }
  };

  // 1. Copy explicit core top-level files (index.html, styles.css, app.js, install.sh)
  for (const name of CORE_TOP_LEVEL_FILES) {
    const srcPath = path.join(SITE_DIR, name);
    if (fs.existsSync(srcPath) && fs.statSync(srcPath).isFile()) {
      copyIntoDist(srcPath, name);
    } else if (
      allowMissingUi &&
      (name === "index.html" || name === "styles.css" || name === "app.js")
    ) {
      if (!quiet) {
        console.log(`[build] skipping missing UI file (--allow-missing-ui): site/${name}`);
      }
    } else {
      throw new Error(`Missing required source file: ${srcPath}`);
    }
  }

  // 2. Copy any optional top-level static files in site/ (.svg, .json, .ico, etc.)
  const topEntries = fs.readdirSync(SITE_DIR, { withFileTypes: true });
  topEntries.sort((a, b) => a.name.localeCompare(b.name));
  for (const entry of topEntries) {
    if (!entry.isFile()) continue;
    if (CORE_TOP_LEVEL_FILES.includes(entry.name)) continue;
    if (entry.name.startsWith(".")) continue;
    const ext = path.extname(entry.name).toLowerCase();
    if (OPTIONAL_TOP_LEVEL_EXTENSIONS.has(ext)) {
      copyIntoDist(path.join(SITE_DIR, entry.name), entry.name);
    }
  }

  // 3. Copy docs/assets/* -> site/dist/assets/* (single source of truth, zero duplicate binaries in git)
  if (!fs.existsSync(DOCS_ASSETS_DIR)) {
    throw new Error(`Missing docs assets directory: ${DOCS_ASSETS_DIR}`);
  }
  copyDirectoryRecursive(DOCS_ASSETS_DIR, "assets");

  // 4. Copy any optional site/assets/* overrides/additions if present
  const siteAssetsDir = path.join(SITE_DIR, "assets");
  if (fs.existsSync(siteAssetsDir) && fs.statSync(siteAssetsDir).isDirectory()) {
    copyDirectoryRecursive(siteAssetsDir, "assets");
  }

  // 5. Recursively copy optional shared/ directory when present
  const stagedSubdirs = [];
  for (const subdir of OPTIONAL_SITE_SUBDIRS) {
    const srcSubdir = path.join(SITE_DIR, subdir);
    if (fs.existsSync(srcSubdir) && fs.statSync(srcSubdir).isDirectory()) {
      copyDirectoryRecursive(srcSubdir, subdir);
      stagedSubdirs.push(subdir);
    }
  }

  // 6. Verify staged dist integrity
  const requiredDistPaths = [
    "install.sh",
    path.join("assets", "logo.svg"),
    path.join("shared", "gathering-animatic.js"),
    path.join("shared", "particles.js"),
  ];
  if (!allowMissingUi) {
    requiredDistPaths.unshift("index.html", "styles.css", "app.js");
  }

  for (const rel of requiredDistPaths) {
    const full = path.join(DIST_DIR, rel);
    if (!fs.existsSync(full) || !fs.statSync(full).isFile()) {
      throw new Error(`Staged artifact verification failed: missing site/dist/${rel}`);
    }
    if (fs.statSync(full).size === 0) {
      throw new Error(`Staged artifact verification failed: empty file site/dist/${rel}`);
    }
  }

  if (!quiet) {
    const subdirsSuffix =
      stagedSubdirs.length > 0
        ? ` [subdirs: ${stagedSubdirs.map((d) => `${d}/`).join(", ")}]`
        : "";
    console.log(
      `[build] Staged ${copiedCount} files (${formatBytes(totalBytes)}) into ${path.relative(ROOT_DIR, DIST_DIR)}/${subdirsSuffix}`,
    );
  }

  return { distDir: DIST_DIR, copiedCount, totalBytes, stagedSubdirs };
}

function parseCliArgs(argv) {
  let allowMissingUi = false;
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--allow-missing-ui") {
      allowMissingUi = true;
    } else if (arg === "-h" || arg === "--help") {
      console.log("Usage: node site/scripts/build.mjs [--allow-missing-ui]");
      process.exit(0);
    } else {
      throw new Error(`Unknown flag: ${arg}`);
    }
  }
  return { allowMissingUi };
}

if (process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href) {
  try {
    const opts = parseCliArgs(process.argv.slice(2));
    buildSite(opts);
  } catch (err) {
    console.error(`[build] error: ${err instanceof Error ? err.message : String(err)}`);
    process.exit(1);
  }
}
