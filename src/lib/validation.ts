/**
 * Shared client-side validation helpers for vault paths, custom layout templates,
 * Canvas institution URLs, and BYO Google Desktop OAuth credentials.
 *
 * Rules are kept in strict parity with the Rust backend validators in
 * `src-tauri/src/auth/types.rs`, `src-tauri/src/vault/layout.rs`, and
 * `src-tauri/src/notebook/oauth.rs`.
 */

export const ALLOWED_VAULT_TEMPLATE_TOKENS = [
  "{institution}",
  "{term}",
  "{term_year}",
  "{course_code}",
  "{course_name}",
  "{category}",
  "{module}",
] as const;

const ALLOWED_VAULT_TEMPLATE_TOKEN_SET: ReadonlySet<string> = new Set(
  ALLOWED_VAULT_TEMPLATE_TOKENS,
);

const ILLEGAL_FS_CHARS_RE = /[<>:"|?*\\]/;

function hasControlChars(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code <= 0x1f || code === 0x7f) {
      return true;
    }
  }
  return false;
}
const WINDOWS_DRIVE_PREFIX_RE = /^[a-zA-Z]:/;
const HOSTNAME_LABEL_RE = /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/i;
const VALID_TLD_RE = /^(?:[a-z]{2,63}|xn--[a-z0-9-]{2,59})$/i;
const IPV4_LITERAL_RE = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/;
const GOOGLE_OAUTH_CLIENT_ID_SUFFIX = ".apps.googleusercontent.com";
const MIN_GOOGLE_OAUTH_CLIENT_SECRET_LEN = 8;

/**
 * Validates a user-entered Locker vault root directory path.
 * Returns a user-facing error message or `null` when valid.
 */
export function validateVaultRoot(vaultRoot: string): string | null {
  const trimmed = vaultRoot.trim();
  if (!trimmed) {
    return "Enter or choose a folder path for your Locker vault.";
  }
  if (hasControlChars(trimmed)) {
    return "Vault folder path contains invalid control characters.";
  }
  return null;
}

/**
 * Validates a Custom Vault Path Template before previewing or applying reorganization.
 * Rejects empty/whitespace templates, `..` traversal segments, leading `/` or Windows
 * drive roots (`C:\`), unclosed `{` or stray `}`, unrecognized `{token}` placeholders,
 * and illegal filesystem characters (`< > : " | ? * \`).
 */
export function validateCustomVaultTemplate(template: string): string | null {
  const trimmed = template.trim();
  if (!trimmed) {
    return "Custom path template cannot be empty. Use folder names or tokens such as {term}/{course_code}.";
  }

  if (
    trimmed.startsWith("/") ||
    trimmed.startsWith("\\") ||
    WINDOWS_DRIVE_PREFIX_RE.test(trimmed)
  ) {
    return "Custom path template must be a relative path inside your vault (cannot start with '/' or a drive letter).";
  }

  const rawSegments = trimmed.split(/[\\/]/);
  for (const seg of rawSegments) {
    if (seg.trim() === "..") {
      return "Custom path template cannot contain '..' path traversal segments.";
    }
  }

  // Validate balanced `{...}` braces and verify every token is recognized.
  let openIndex = -1;
  for (let i = 0; i < trimmed.length; i += 1) {
    const ch = trimmed[i];
    if (ch === "{") {
      if (openIndex !== -1) {
        return "Unclosed '{' placeholder in custom path template.";
      }
      openIndex = i;
    } else if (ch === "}") {
      if (openIndex === -1) {
        return "Stray '}' in custom path template without a matching '{'.";
      }
      const token = trimmed.slice(openIndex, i + 1);
      if (token === "{}") {
        return `Empty '{}' placeholder is not allowed. Allowed tokens: ${ALLOWED_VAULT_TEMPLATE_TOKENS.join(", ")}.`;
      }
      if (!ALLOWED_VAULT_TEMPLATE_TOKEN_SET.has(token)) {
        return `Unrecognized placeholder ${token}. Allowed tokens: ${ALLOWED_VAULT_TEMPLATE_TOKENS.join(", ")}.`;
      }
      openIndex = -1;
    }
  }

  if (openIndex !== -1) {
    return "Unclosed '{' placeholder in custom path template.";
  }

  if (ILLEGAL_FS_CHARS_RE.test(trimmed) || hasControlChars(trimmed)) {
    return 'Custom path template contains illegal filesystem characters (< > : " | ? * \\).';
  }

  const hasNonEmptySegment = trimmed
    .split("/")
    .some((seg) => seg.trim().length > 0);
  if (!hasNonEmptySegment) {
    return "Custom path template must include at least one folder segment.";
  }

  return null;
}

function hasNonAuthorityScheme(raw: string): boolean {
  // Bracketed IPv6 literal like `[::1]:8080/path` is a host, never a scheme.
  if (raw.startsWith("[")) {
    return false;
  }

  const authorityEnd = raw.search(/[/?#]/);
  const prefix = authorityEnd === -1 ? raw : raw.slice(0, authorityEnd);
  const colonIdx = prefix.indexOf(":");
  if (colonIdx === -1) {
    return false;
  }

  const beforeColon = prefix.slice(0, colonIdx);
  const afterColon = prefix.slice(colonIdx + 1);

  // Treat `host:port` (numeric port 1..65535) as an authority host rather than a scheme.
  if (/^\d+$/.test(afterColon)) {
    const port = Number(afterColon);
    if (port >= 1 && port <= 65535) {
      return false;
    }
  }

  return /^[a-zA-Z][a-zA-Z0-9+.-]*$/.test(beforeColon);
}

function isValidIpv4Literal(host: string): boolean {
  const match = host.match(IPV4_LITERAL_RE);
  if (!match) return false;
  for (let i = 1; i <= 4; i += 1) {
    const octet = Number(match[i]);
    if (!Number.isInteger(octet) || octet < 0 || octet > 255) {
      return false;
    }
  }
  return true;
}

function isLoopbackHost(hostname: string): boolean {
  const lower = hostname.toLowerCase();
  if (lower === "localhost" || lower === "::1" || lower === "[::1]") {
    return true;
  }
  if (isValidIpv4Literal(lower) && lower.startsWith("127.")) {
    return true;
  }
  return false;
}

function extractRawHostFromCandidate(candidate: string): {
  rawAuthority: string;
  rawHost: string;
} {
  const schemeSep = candidate.indexOf("://");
  const afterScheme =
    schemeSep === -1 ? candidate : candidate.slice(schemeSep + 3);
  const authorityEnd = afterScheme.search(/[/?#]/);
  const rawAuthority =
    authorityEnd === -1 ? afterScheme : afterScheme.slice(0, authorityEnd);

  if (rawAuthority.startsWith("[")) {
    const closeBracket = rawAuthority.indexOf("]");
    const rawHost =
      closeBracket === -1
        ? rawAuthority
        : rawAuthority.slice(0, closeBracket + 1);
    return { rawAuthority, rawHost };
  }

  const colonIdx = rawAuthority.lastIndexOf(":");
  const rawHost =
    colonIdx === -1 ? rawAuthority : rawAuthority.slice(0, colonIdx);
  return { rawAuthority, rawHost };
}

export interface ValidateCanvasHostOptions {
  /** Allow `http://localhost` / `http://127.0.0.1` (defaults to `import.meta.env.DEV`). */
  allowLocalhostHttp?: boolean;
}

/**
 * Validates a user-entered Canvas institution URL / hostname, matching Rust
 * `normalize_institution_url` rules.
 *
 * Rejects empty input, whitespace, embedded credentials, non-HTTPS schemes
 * (`javascript:`, `data:`, `http://` except localhost/127.0.0.1 when permitted),
 * dotless hostnames (`foobar`, `notadomain`), empty domain labels (`canvas..edu`),
 * and malformed hostnames.
 */
export function validateCanvasHostInput(
  raw: string,
  options?: ValidateCanvasHostOptions,
): string | null {
  const trimmed = raw.trim();
  if (!trimmed) {
    return "Enter your school's Canvas URL (for example, canvas.university.edu).";
  }

  if (/\s/.test(trimmed)) {
    return "Canvas URL must not contain spaces or whitespace.";
  }

  const allowLocalhostHttp =
    options?.allowLocalhostHttp ?? Boolean(import.meta.env?.DEV);

  let candidate: string;
  if (trimmed.includes("://")) {
    candidate = trimmed;
  } else {
    if (hasNonAuthorityScheme(trimmed)) {
      return "Canvas URL must use https:// (unsupported URL scheme).";
    }
    candidate = `https://${trimmed}`;
  }

  const { rawAuthority, rawHost } = extractRawHostFromCandidate(candidate);
  if (rawAuthority.includes("@")) {
    return "Canvas URL must not contain embedded credentials.";
  }

  let parsed: URL;
  try {
    parsed = new URL(candidate);
  } catch {
    return "Enter a valid Canvas URL (for example, canvas.university.edu).";
  }

  if (parsed.username || parsed.password) {
    return "Canvas URL must not contain embedded credentials.";
  }

  const hostname = parsed.hostname.toLowerCase();
  if (!hostname || !rawHost) {
    return "Canvas URL is missing a valid hostname (for example, canvas.university.edu).";
  }

  const isLocalhost = isLoopbackHost(hostname);
  if (parsed.protocol === "https:") {
    // Allowed
  } else if (parsed.protocol === "http:") {
    if (!(allowLocalhostHttp && isLocalhost)) {
      return "Canvas URL must use HTTPS (http:// is only allowed for localhost in development).";
    }
  } else {
    const schemeLabel = parsed.protocol.replace(/:$/, "");
    return `Unsupported URL scheme '${schemeLabel}': Canvas URL must use https://.`;
  }

  const rawHostLower = rawHost.toLowerCase();

  // Bracketed IPv6 literal (validated by URL parser)
  if (rawHostLower.startsWith("[") && rawHostLower.endsWith("]")) {
    return null;
  }

  // Reject shorthand integer/hex IP forms (e.g. `12345`) that JS `new URL` coerces to IPv4
  if (isValidIpv4Literal(rawHostLower)) {
    return null;
  }

  if (
    rawHostLower.startsWith(".") ||
    rawHostLower.endsWith(".") ||
    rawHostLower.includes("..") ||
    hostname.startsWith(".") ||
    hostname.endsWith(".") ||
    hostname.includes("..")
  ) {
    return `Invalid Canvas hostname '${rawHost}'. Enter a full domain such as canvas.university.edu.`;
  }

  if (isLocalhost && hostname === "localhost") {
    return null;
  }

  if (!hostname.includes(".")) {
    return `Invalid Canvas hostname '${rawHost}'. Enter a full domain such as canvas.university.edu.`;
  }

  const labels = hostname.split(".");
  for (const label of labels) {
    if (!HOSTNAME_LABEL_RE.test(label)) {
      return `Invalid Canvas hostname '${rawHost}'. Enter a full domain such as canvas.university.edu.`;
    }
  }

  const tld = labels[labels.length - 1];
  if (!VALID_TLD_RE.test(tld)) {
    return `Invalid Canvas hostname '${rawHost}'. Enter a full domain such as canvas.university.edu.`;
  }

  return null;
}

/**
 * Validates custom Google Desktop OAuth (BYO) credentials before persisting to Keychain.
 * Requires a non-empty Client ID without whitespace ending in `.apps.googleusercontent.com`
 * and a non-empty Client Secret without whitespace of at least 8 characters.
 */
export function validateGoogleOAuthCredentials(
  clientId: string,
  clientSecret: string,
): string | null {
  const trimmedId = clientId.trim();
  const trimmedSecret = clientSecret.trim();

  if (!trimmedId || !trimmedSecret) {
    return "Enter both a Desktop OAuth Client ID and Client Secret.";
  }

  if (/\s/.test(trimmedId)) {
    return "Desktop OAuth Client ID must not contain spaces or whitespace.";
  }

  const lowerId = trimmedId.toLowerCase();
  if (
    !lowerId.endsWith(GOOGLE_OAUTH_CLIENT_ID_SUFFIX) ||
    trimmedId.length <= GOOGLE_OAUTH_CLIENT_ID_SUFFIX.length
  ) {
    return "Enter a valid Google Desktop OAuth Client ID ending in .apps.googleusercontent.com.";
  }

  const prefix = trimmedId.slice(0, -GOOGLE_OAUTH_CLIENT_ID_SUFFIX.length);
  if (
    !prefix ||
    prefix.startsWith(".") ||
    prefix.endsWith(".") ||
    !/^[A-Za-z0-9._-]+$/.test(prefix)
  ) {
    return "Enter a valid Google Desktop OAuth Client ID ending in .apps.googleusercontent.com.";
  }

  if (/\s/.test(trimmedSecret)) {
    return "Client Secret must not contain spaces or whitespace.";
  }

  if (trimmedSecret.length < MIN_GOOGLE_OAUTH_CLIENT_SECRET_LEN) {
    return `Client Secret must be at least ${MIN_GOOGLE_OAUTH_CLIENT_SECRET_LEN} characters long.`;
  }

  return null;
}
