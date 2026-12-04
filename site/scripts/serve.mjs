#!/usr/bin/env node
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { buildSite, DIST_DIR } from "./build.mjs";

const MIME_TYPES = {
  ".html": "text/html; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".mjs": "text/javascript; charset=utf-8",
  ".json": "application/json; charset=utf-8",
  ".webmanifest": "application/manifest+json; charset=utf-8",
  ".sh": "text/plain; charset=utf-8",
  ".ps1": "text/plain; charset=utf-8",
  ".txt": "text/plain; charset=utf-8",
  ".xml": "application/xml; charset=utf-8",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".gif": "image/gif",
  ".jpg": "image/jpeg",
  ".jpeg": "image/jpeg",
  ".webp": "image/webp",
  ".avif": "image/avif",
  ".ico": "image/x-icon",
  ".woff2": "font/woff2",
  ".woff": "font/woff",
};

function parseArgs(argv) {
  let port = 4173;
  let host = "127.0.0.1";
  let allowMissingUi = false;
  let skipBuild = false;

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--port" || arg === "-p") {
      const next = argv[i + 1];
      if (!next || Number.isNaN(Number(next))) {
        throw new Error(`Invalid or missing port value after ${arg}`);
      }
      port = Number(next);
      i += 1;
    } else if (arg.startsWith("--port=")) {
      port = Number(arg.slice("--port=".length));
      if (Number.isNaN(port)) {
        throw new Error(`Invalid port value in ${arg}`);
      }
    } else if (arg === "--host") {
      const next = argv[i + 1];
      if (!next) throw new Error("Missing host value after --host");
      host = next;
      i += 1;
    } else if (arg.startsWith("--host=")) {
      host = arg.slice("--host=".length);
    } else if (arg === "--allow-missing-ui") {
      allowMissingUi = true;
    } else if (arg === "--no-build") {
      skipBuild = true;
    } else if (arg === "-h" || arg === "--help") {
      console.log(
        "Usage: node site/scripts/serve.mjs [--port <port>] [--host <host>] [--allow-missing-ui] [--no-build]",
      );
      process.exit(0);
    } else {
      throw new Error(`Unknown argument: ${arg}`);
    }
  }

  return { port, host, allowMissingUi, skipBuild };
}

function resolveRequestTarget(rawPathname, rawSearch = "", distDir = DIST_DIR) {
  let decoded;
  try {
    decoded = decodeURIComponent(rawPathname);
  } catch {
    return { kind: "not_found" };
  }

  if (decoded.includes("\0")) {
    return { kind: "not_found" };
  }

  const hasTrailingSlash = decoded.endsWith("/");
  const normalizedRel = decoded.replace(/^\/+/, "");
  const candidate = path.resolve(distDir, normalizedRel || ".");

  if (candidate !== distDir && !candidate.startsWith(`${distDir}${path.sep}`)) {
    return { kind: "not_found" };
  }

  if (!fs.existsSync(candidate)) {
    return { kind: "not_found" };
  }

  const stat = fs.statSync(candidate);

  if (stat.isDirectory()) {
    const indexFile = path.join(candidate, "index.html");
    if (!fs.existsSync(indexFile) || !fs.statSync(indexFile).isFile()) {
      return { kind: "not_found" };
    }

    // Redirect directory URLs without a trailing slash so relative asset paths resolve cleanly.
    if (!hasTrailingSlash) {
      const cleanPath = `/${rawPathname.replace(/^\/+/, "").replace(/\/+$/, "")}/`;
      return { kind: "redirect", location: `${cleanPath}${rawSearch}` };
    }

    return { kind: "file", filePath: indexFile };
  }

  if (!stat.isFile() || hasTrailingSlash) {
    return { kind: "not_found" };
  }

  return { kind: "file", filePath: candidate };
}

export function createStaticServer({ distDir = DIST_DIR } = {}) {
  return http.createServer((req, res) => {
    const method = req.method || "GET";
    if (method !== "GET" && method !== "HEAD") {
      res.writeHead(405, {
        "Content-Type": "text/plain; charset=utf-8",
        Allow: "GET, HEAD",
      });
      res.end("Method Not Allowed\n");
      return;
    }

    const rawUrl = req.url || "/";
    const hashIdx = rawUrl.indexOf("#");
    const withoutHash = hashIdx === -1 ? rawUrl : rawUrl.slice(0, hashIdx);
    const queryIdx = withoutHash.indexOf("?");
    const rawPathname = queryIdx === -1 ? withoutHash : withoutHash.slice(0, queryIdx);
    const rawSearch = queryIdx === -1 ? "" : withoutHash.slice(queryIdx);

    const target = resolveRequestTarget(rawPathname || "/", rawSearch, distDir);

    if (target.kind === "redirect") {
      res.writeHead(302, {
        Location: target.location,
        "Content-Type": "text/plain; charset=utf-8",
        "Cache-Control": "no-cache",
      });
      res.end(method === "HEAD" ? undefined : `Redirecting to ${target.location}\n`);
      return;
    }

    if (target.kind !== "file") {
      res.writeHead(404, { "Content-Type": "text/plain; charset=utf-8" });
      res.end(method === "HEAD" ? undefined : "404 Not Found\n");
      return;
    }

    const { filePath } = target;
    const ext = path.extname(filePath).toLowerCase();
    const contentType = MIME_TYPES[ext] || "application/octet-stream";
    const stat = fs.statSync(filePath);

    res.writeHead(200, {
      "Content-Type": contentType,
      "Content-Length": stat.size,
      "Cache-Control": "no-cache",
      "X-Content-Type-Options": "nosniff",
    });

    if (method === "HEAD") {
      res.end();
      return;
    }

    const stream = fs.createReadStream(filePath);
    stream.on("error", () => {
      if (!res.headersSent) {
        res.writeHead(500, { "Content-Type": "text/plain; charset=utf-8" });
      }
      res.end("Internal Server Error\n");
    });
    stream.pipe(res);
  });
}

if (process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href) {
  try {
    const { port, host, allowMissingUi, skipBuild } = parseArgs(process.argv.slice(2));
    if (!skipBuild) {
      buildSite({ allowMissingUi });
    }

    const server = createStaticServer();
    server.listen(port, host, () => {
      const addr = server.address();
      const boundPort = typeof addr === "object" && addr ? addr.port : port;
      console.log(`[serve] Serving site/dist at http://${host}:${boundPort}/`);
    });

    const shutdown = () => {
      server.close(() => process.exit(0));
    };
    process.on("SIGINT", shutdown);
    process.on("SIGTERM", shutdown);
  } catch (err) {
    console.error(`[serve] error: ${err instanceof Error ? err.message : String(err)}`);
    process.exit(1);
  }
}
