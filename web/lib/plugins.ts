import { Buffer } from "node:buffer";
import { createHash } from "node:crypto";

import { PluginPublicKeyError, trustedPluginPublicKeys } from "./plugin-keys";

export const PLUGIN_INDEX_REVALIDATE_SECONDS = 10 * 60;
export const MAX_PLUGIN_ARCHIVE_BYTES = 20 * 1024 * 1024;

const DEFAULT_REPOSITORY = "moonyxk/wsd-plugins";
const MAX_INDEX_BYTES = 1024 * 1024;
const MAX_GITHUB_PAGES = 5;
const GITHUB_PAGE_SIZE = 100;
const ID_PATTERN = /^[a-z0-9][a-z0-9_-]{0,99}$/;
const SEMVER_PATTERN =
  /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-([0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*))?(?:\+([0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*))?$/;
const SHA256_PATTERN = /^[0-9a-f]{64}$/;
const SUPPORTED_CAPABILITIES = new Set(["input", "storage"]);
const INDEX_FIELDS = new Set([
  "id",
  "name",
  "version",
  "description",
  "capabilities",
  "size",
  "sha256",
  "signature_key",
  "download_url",
  "icon_url",
]);

export interface PluginIndexEntry {
  id: string;
  name: string;
  version: string;
  description: string;
  capabilities: string[];
  size: number;
  sha256: string;
  signature_key: string;
  download_url: string;
  icon_url: string | null;
}

export interface PluginRelease {
  tag: string;
  name: string;
  published_at: string;
  release_url: string;
  notes: string;
  plugin: PluginIndexEntry;
}

export interface PluginCatalog {
  repository: string;
  plugins: PluginIndexEntry[];
  history: Record<string, PluginRelease[]>;
  warnings: string[];
  signature_trust: Record<string, "official" | "unknown">;
  fetched_at: string;
}

export interface PluginCatalogOptions {
  env?: Record<string, string | undefined>;
  fetch?: typeof fetch;
  now?: () => Date;
}

export class PluginCatalogError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "PluginCatalogError";
  }
}

export function pluginRepository(
  env: Record<string, string | undefined> = process.env,
): string {
  const repository = env.GITHUB_PLUGINS_REPO?.trim() || DEFAULT_REPOSITORY;
  if (
    repository.length > 200 ||
    !/^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/.test(repository)
  ) {
    throw new PluginCatalogError("GITHUB_PLUGINS_REPO ist ungültig");
  }
  return repository;
}

export async function getPluginCatalog(
  options: PluginCatalogOptions = {},
): Promise<PluginCatalog> {
  const env = options.env ?? process.env;
  const request = options.fetch ?? fetch;
  const now = options.now?.() ?? new Date();
  const repository = pluginRepository(env);
  const token =
    env.GITHUB_PLUGINS_READ_TOKEN?.trim() || env.GITHUB_TOKEN?.trim() || undefined;
  const github = new GitHubReadClient(repository, token, request);
  const [rootResult, releasesResult] = await Promise.allSettled([
    github.readRootIndex(),
    github.readReleases(),
  ]);
  const warnings: string[] = [];
  let trustedSignatureKeys = new Set<string>();
  try {
    trustedSignatureKeys = new Set(
      trustedPluginPublicKeys(env.WSD_PLUGIN_PUBKEY).map((key) =>
        key.toString("base64"),
      ),
    );
  } catch (error) {
    warnings.push(
      error instanceof PluginPublicKeyError
        ? error.message
        : "WSD_PLUGIN_PUBKEY ist ungültig",
    );
  }
  let rootEntries: PluginIndexEntry[] = [];
  let releases: PluginRelease[] = [];
  if (rootResult.status === "fulfilled") {
    rootEntries = rootResult.value;
  } else {
    const missing = rootResult.reason instanceof GitHubMissingResource;
    if (!missing) {
      warnings.push(publicGitHubError(rootResult.reason, "Root-Index nicht verfügbar"));
    }
  }
  if (releasesResult.status === "fulfilled") {
    releases = releasesResult.value.releases;
    warnings.push(...releasesResult.value.warnings);
  } else {
    warnings.push(
      publicGitHubError(releasesResult.reason, "Release-Verlauf nicht verfügbar"),
    );
  }
  if (
    rootResult.status === "rejected" &&
    !(rootResult.reason instanceof GitHubMissingResource) &&
    releasesResult.status === "rejected"
  ) {
    throw new PluginCatalogError("Der Plugin-Index von GitHub ist nicht erreichbar");
  }

  const identities = new Map<string, PluginIndexEntry>();
  for (const entry of rootEntries) {
    identities.set(identity(entry.id, entry.version), entry);
  }
  for (const release of releases) {
    const key = identity(release.plugin.id, release.plugin.version);
    const existing = identities.get(key);
    if (existing && !sameEntry(existing, release.plugin)) {
      throw new PluginCatalogError(
        `Root-Index und Release-Metadaten widersprechen sich für ${key}`,
      );
    }
    identities.set(key, release.plugin);
  }

  const history: Record<string, PluginRelease[]> = {};
  for (const release of releases) {
    (history[release.plugin.id] ??= []).push(release);
  }
  for (const entries of Object.values(history)) {
    entries.sort((left, right) => compareSemVer(right.plugin.version, left.plugin.version));
  }
  const latest = new Map<string, PluginIndexEntry>();
  for (const entry of identities.values()) {
    const previous = latest.get(entry.id);
    if (!previous || compareSemVer(entry.version, previous.version) > 0) {
      latest.set(entry.id, entry);
    }
  }
  const signature_trust: Record<string, "official" | "unknown"> = {};
  const plugins = [...latest.values()]
    .filter((plugin) => {
      if (
        trustedSignatureKeys.size > 0 &&
        !trustedSignatureKeys.has(plugin.signature_key)
      ) {
        warnings.push(
          `Plugin ${plugin.id} wurde wegen unbekanntem Publisher-Key nicht als offiziell gelistet`,
        );
        return false;
      }
      signature_trust[plugin.id] =
        trustedSignatureKeys.size === 0 ? "unknown" : "official";
      return true;
    })
    .sort((left, right) => left.name.localeCompare(right.name, "de"));
  return {
    repository,
    plugins,
    history,
    warnings: [...new Set(warnings)],
    signature_trust,
    fetched_at: now.toISOString(),
  };
}

export function getPluginById(
  catalog: PluginCatalog,
  id: string,
): { plugin: PluginIndexEntry; history: PluginRelease[] } | null {
  if (!ID_PATTERN.test(id)) {
    return null;
  }
  const plugin = catalog.plugins.find((candidate) => candidate.id === id);
  if (!plugin) {
    return null;
  }
  return {
    plugin,
    history: catalog.history[id] ?? [],
  };
}

export function validatePluginIndex(
  value: unknown,
  repository = DEFAULT_REPOSITORY,
): PluginIndexEntry[] {
  repository = pluginRepository({ GITHUB_PLUGINS_REPO: repository });
  let entries: unknown[];
  if (Array.isArray(value)) {
    entries = value;
  } else if (
    isRecord(value) &&
    value.schema_version === 1 &&
    Array.isArray(value.plugins)
  ) {
    const fields = Object.keys(value);
    if (fields.some((field) => field !== "schema_version" && field !== "plugins")) {
      throw new PluginCatalogError("Plugin-Index enthält unbekannte Felder");
    }
    entries = value.plugins;
  } else {
    throw new PluginCatalogError("Plugin-Index hat ein unbekanntes Schema");
  }
  const result = entries.map((entry) => validatePluginEntry(entry, repository));
  const seen = new Set<string>();
  for (const entry of result) {
    const key = identity(entry.id, entry.version);
    if (seen.has(key)) {
      throw new PluginCatalogError(`Plugin-Index enthält ${key} mehrfach`);
    }
    seen.add(key);
  }
  return result;
}

export function validatePluginEntry(
  value: unknown,
  repository: string,
): PluginIndexEntry {
  if (!isRecord(value) || Object.keys(value).some((field) => !INDEX_FIELDS.has(field))) {
    throw new PluginCatalogError("Plugin-Eintrag enthält unbekannte oder fehlende Felder");
  }
  if ([...INDEX_FIELDS].some((field) => !(field in value))) {
    throw new PluginCatalogError("Plugin-Eintrag enthält unbekannte oder fehlende Felder");
  }
  const id = requiredString(value.id, "id", 100);
  if (!ID_PATTERN.test(id)) {
    throw new PluginCatalogError("Plugin-ID ist ungültig");
  }
  const name = requiredString(value.name, "name", 160);
  if (
    !name.trim() ||
    /[\u0000-\u0008\u000b\u000c\u000e-\u001f]/.test(name)
  ) {
    throw new PluginCatalogError("Plugin-Name ist leer");
  }
  const version = requiredString(value.version, "version", 100);
  validateSemVer(version);
  const description =
    typeof value.description === "string" ? value.description.slice(0, 4001) : null;
  if (description === null || description.length > 4000 || /[\u0000-\u0008\u000b\u000c\u000e-\u001f]/.test(description)) {
    throw new PluginCatalogError("Plugin-Beschreibung ist ungültig");
  }
  const capabilities = validateCapabilities(value.capabilities);
  const size = value.size;
  if (
    typeof size !== "number" ||
    !Number.isSafeInteger(size) ||
    size < 1 ||
    size > MAX_PLUGIN_ARCHIVE_BYTES
  ) {
    throw new PluginCatalogError("Plugin-Größe ist ungültig");
  }
  const sha256 = requiredString(value.sha256, "sha256", 64);
  if (!SHA256_PATTERN.test(sha256)) {
    throw new PluginCatalogError("Plugin-Hash ist ungültig");
  }
  const signatureKey = requiredString(value.signature_key, "signature_key", 64);
  if (!decodePublicKey(signatureKey)) {
    throw new PluginCatalogError("Offizieller Signaturschlüssel ist ungültig");
  }
  const tag = `${id}-v${version}`;
  const packageName = `${id}-${version}.wsd`;
  const expectedDownload = releaseAssetUrl(repository, tag, packageName);
  const downloadUrl = requiredString(value.download_url, "download_url", 500);
  if (downloadUrl !== expectedDownload) {
    throw new PluginCatalogError("Plugin-Download-URL ist nicht vertrauenswürdig");
  }
  let iconUrl: string | null = null;
  if (value.icon_url !== null) {
    const icon = requiredString(value.icon_url, "icon_url", 500);
    if (icon !== releaseAssetUrl(repository, tag, `${id}-${version}.png`)) {
      throw new PluginCatalogError("Plugin-Icon-URL ist nicht vertrauenswürdig");
    }
    iconUrl = icon;
  }
  return {
    id,
    name,
    version,
    description,
    capabilities,
    size,
    sha256,
    signature_key: signatureKey,
    download_url: downloadUrl,
    icon_url: iconUrl,
  };
}

export function compareSemVer(left: string, right: string): number {
  const a = semverParts(left);
  const b = semverParts(right);
  for (let index = 0; index < 3; index += 1) {
    if (a.core[index] !== b.core[index]) {
      return a.core[index] < b.core[index] ? -1 : 1;
    }
  }
  if (!a.pre && b.pre) return 1;
  if (a.pre && !b.pre) return -1;
  if (!a.pre || !b.pre) return 0;
  const length = Math.max(a.pre.length, b.pre.length);
  for (let index = 0; index < length; index += 1) {
    const leftPart = a.pre[index];
    const rightPart = b.pre[index];
    if (leftPart === undefined) return -1;
    if (rightPart === undefined) return 1;
    if (leftPart === rightPart) continue;
    const leftNumeric = /^\d+$/.test(leftPart);
    const rightNumeric = /^\d+$/.test(rightPart);
    if (leftNumeric && rightNumeric) {
      const leftNumber = BigInt(leftPart);
      const rightNumber = BigInt(rightPart);
      return leftNumber < rightNumber ? -1 : 1;
    }
    if (leftNumeric) return -1;
    if (rightNumeric) return 1;
    return leftPart < rightPart ? -1 : 1;
  }
  return 0;
}

export function isNewerPluginVersion(candidate: string, current: string): boolean {
  return compareSemVer(candidate, current) > 0;
}

export function formatPluginBytes(bytes: number): string {
  if (bytes < 1024 * 1024) {
    return `${Math.max(1, Math.round(bytes / 1024))} KB`;
  }
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

export function releaseAssetUrl(
  repository: string,
  tag: string,
  filename: string,
): string {
  return `https://github.com/${repository}/releases/download/${encodeURIComponent(tag)}/${encodeURIComponent(filename)}`;
}

class GitHubMissingResource extends Error {}

class GitHubReadClient {
  constructor(
    private readonly repository: string,
    private readonly token: string | undefined,
    private readonly request: typeof fetch,
  ) {}

  async readRootIndex(): Promise<PluginIndexEntry[]> {
    const response = await this.get(
      `/repos/${this.repository}/contents/index.json?ref=main`,
      "application/vnd.github.raw+json",
    );
    if (response.status === 404) {
      throw new GitHubMissingResource("index.json fehlt");
    }
    if (!response.ok) {
      throw new Error(`GitHub antwortete mit HTTP ${response.status}`);
    }
    const bytes = await readLimited(response, MAX_INDEX_BYTES);
    let parsed: unknown;
    try {
      parsed = JSON.parse(Buffer.from(bytes).toString("utf8"));
    } catch {
      throw new PluginCatalogError("Root-Index ist kein gültiges JSON");
    }
    return validatePluginIndex(parsed, this.repository);
  }

  async readReleases(): Promise<{ releases: PluginRelease[]; warnings: string[] }> {
    const releases: PluginRelease[] = [];
    const warnings: string[] = [];
    for (let page = 1; page <= MAX_GITHUB_PAGES; page += 1) {
      const response = await this.get(
        `/repos/${this.repository}/releases?per_page=${GITHUB_PAGE_SIZE}&page=${page}`,
      );
      if (!response.ok) {
        throw new Error(`GitHub antwortete mit HTTP ${response.status}`);
      }
      const bytes = await readLimited(response, MAX_INDEX_BYTES);
      let parsed: unknown;
      try {
        parsed = JSON.parse(Buffer.from(bytes).toString("utf8"));
      } catch {
        throw new PluginCatalogError("Release-Liste ist kein gültiges JSON");
      }
      if (!Array.isArray(parsed)) {
        throw new PluginCatalogError("Release-Liste hat ein unbekanntes Format");
      }
      for (const [index, release] of parsed.entries()) {
        try {
          const parsedRelease = this.parseRelease(release);
          if (parsedRelease) {
            releases.push(parsedRelease);
          }
        } catch {
          warnings.push(`Release ${page}:${index + 1} wurde wegen ungültiger Metadaten ignoriert`);
        }
      }
      if (parsed.length < GITHUB_PAGE_SIZE) break;
      if (page === MAX_GITHUB_PAGES) {
        throw new PluginCatalogError(
          "GitHub-Release-Verlauf ist größer als das sichere Leselimit",
        );
      }
    }
    const identities = new Set<string>();
    for (const release of releases) {
      const key = identity(release.plugin.id, release.plugin.version);
      if (identities.has(key)) {
        throw new PluginCatalogError(`Mehrere Releases deklarieren ${key}`);
      }
      identities.add(key);
    }
    return { releases, warnings };
  }

  private parseRelease(value: unknown): PluginRelease | null {
    if (!isRecord(value) || value.draft === true) return null;
    if (
      value.draft !== false ||
      typeof value.prerelease !== "boolean" ||
      !Number.isSafeInteger(value.id) ||
      (value.id as number) <= 0
    ) {
      throw new PluginCatalogError("GitHub-Release-Status ist ungültig");
    }
    const tag = typeof value.tag_name === "string" ? value.tag_name : "";
    const expected = tagIdentity(tag);
    if (!expected) return null;
    const body = typeof value.body === "string" && value.body.length <= 64_000 ? value.body : "";
    let metadata: unknown;
    try {
      metadata = JSON.parse(body);
    } catch {
      throw new PluginCatalogError("Release-Body enthält kein Plugin-Metadatenobjekt");
    }
    const plugin = validatePluginEntry(metadata, this.repository);
    if (plugin.id !== expected.id || plugin.version !== expected.version) {
      throw new PluginCatalogError("Release-Tag und Paketidentität unterscheiden sich");
    }
    if (value.prerelease !== plugin.version.split("+", 1)[0].includes("-")) {
      throw new PluginCatalogError(
        "Release-Prerelease-Status passt nicht zur Plugin-Version",
      );
    }
    const published = requiredString(value.published_at, "published_at", 40);
    if (!Number.isFinite(Date.parse(published))) {
      throw new PluginCatalogError("Release-Datum ist ungültig");
    }
    const releaseUrl = requiredString(value.html_url, "html_url", 500);
    const expectedReleaseUrl = releasePageUrl(this.repository, tag);
    if (releaseUrl !== expectedReleaseUrl) {
      throw new PluginCatalogError("Release-URL ist nicht vertrauenswürdig");
    }
    if (!Array.isArray(value.assets)) {
      throw new PluginCatalogError("Release-Assets fehlen");
    }
    validateReleaseAssets(value.assets, this.repository, tag, plugin);
    return {
      tag,
      name: releaseName(value.name, plugin),
      published_at: published,
      release_url: releaseUrl,
      notes: plugin.description,
      plugin,
    };
  }

  private async get(path: string, accept = "application/vnd.github+json"): Promise<Response> {
    const headers: Record<string, string> = {
      Accept: accept,
      "User-Agent": "WirelessStreamDeck-Web",
      "X-GitHub-Api-Version": "2022-11-28",
    };
    if (this.token) {
      headers.Authorization = `Bearer ${this.token}`;
    }
    let response: Response;
    try {
      response = await this.request(`https://api.github.com${path}`, {
        headers,
        cache: "force-cache",
        next: { revalidate: PLUGIN_INDEX_REVALIDATE_SECONDS },
      });
    } catch {
      throw new PluginCatalogError("GitHub-Verbindung fehlgeschlagen");
    }
    return response;
  }
}

function validateReleaseAssets(
  value: unknown[],
  repository: string,
  tag: string,
  plugin: PluginIndexEntry,
): void {
  const packageName = `${plugin.id}-${plugin.version}.wsd`;
  const iconName = `${plugin.id}-${plugin.version}.png`;
  const expectedNames = new Set([packageName, "index.json"]);
  if (plugin.icon_url !== null) expectedNames.add(iconName);
  const matching = value.filter(
    (asset): asset is Record<string, unknown> => isRecord(asset) && typeof asset.name === "string",
  );
  if (matching.length !== value.length) {
    throw new PluginCatalogError("Release enthält ungültige Assets");
  }
  const packageAsset = assetNamed(matching, packageName);
  if (!packageAsset) {
    throw new PluginCatalogError("Release enthält das Plugin-Paket nicht");
  }
  validateAsset(packageAsset, packageName, repository, tag, plugin.size, plugin.sha256);
  for (const asset of matching) {
    if (!expectedNames.has(asset.name as string)) {
      throw new PluginCatalogError("Release enthält unerwartete Assets");
    }
  }
  if (!assetNamed(matching, "index.json")) {
    throw new PluginCatalogError("Release enthält index.json nicht");
  }
  const index = assetNamed(matching, "index.json")!;
  const indexBytes = Buffer.from(`${JSON.stringify([plugin], null, 2)}\n`, "utf8");
  validateAsset(
    index,
    "index.json",
    repository,
    tag,
    indexBytes.length,
    createHash("sha256").update(indexBytes).digest("hex"),
  );
  if (plugin.icon_url !== null) {
    const icon = assetNamed(matching, iconName);
    if (!icon) throw new PluginCatalogError("Release enthält das Icon nicht");
    validateAsset(icon, iconName, repository, tag, null, null);
  }
}

function validateAsset(
  asset: Record<string, unknown>,
  name: string,
  repository: string,
  tag: string,
  expectedSize: number | null,
  expectedHash: string | null,
): void {
  if (asset.state !== "uploaded") {
    throw new PluginCatalogError(`Asset ${name} ist nicht hochgeladen`);
  }
  if (
    typeof asset.size !== "number" ||
    !Number.isSafeInteger(asset.size) ||
    asset.size <= 0 ||
    (expectedSize !== null && asset.size !== expectedSize)
  ) {
    throw new PluginCatalogError(`Asset-Größe für ${name} ist ungültig`);
  }
  if (name.endsWith(".wsd") && asset.size > MAX_PLUGIN_ARCHIVE_BYTES) {
    throw new PluginCatalogError("Plugin-Asset ist zu groß");
  }
  if (name.endsWith(".png") && asset.size > 4 * 1024 * 1024) {
    throw new PluginCatalogError("Plugin-Icon ist zu groß");
  }
  if (expectedHash !== null && asset.digest !== `sha256:${expectedHash}`) {
    throw new PluginCatalogError(`Asset-Hash für ${name} ist ungültig`);
  }
  const url = requiredString(asset.browser_download_url, "browser_download_url", 500);
  if (url !== releaseAssetUrl(repository, tag, name)) {
    throw new PluginCatalogError(`Asset-URL für ${name} ist nicht vertrauenswürdig`);
  }
}

function assetNamed(
  assets: Record<string, unknown>[],
  name: string,
): Record<string, unknown> | null {
  const matches = assets.filter((asset) => asset.name === name);
  if (matches.length > 1) {
    throw new PluginCatalogError(`Release enthält ${name} mehrfach`);
  }
  return matches[0] ?? null;
}

async function readLimited(response: Response, limit: number): Promise<Uint8Array> {
  const length = Number(response.headers.get("content-length"));
  if (Number.isFinite(length) && length > limit) {
    throw new PluginCatalogError("GitHub-Antwort ist zu groß");
  }
  if (!response.body) {
    const data = new Uint8Array(await response.arrayBuffer());
    if (data.byteLength > limit) throw new PluginCatalogError("GitHub-Antwort ist zu groß");
    return data;
  }
  const reader = response.body.getReader();
  const chunks: Uint8Array[] = [];
  let received = 0;
  try {
    while (true) {
      const chunk = await reader.read();
      if (chunk.done) break;
      received += chunk.value.byteLength;
      if (received > limit) {
        await reader.cancel();
        throw new PluginCatalogError("GitHub-Antwort ist zu groß");
      }
      chunks.push(chunk.value);
    }
  } finally {
    reader.releaseLock();
  }
  const result = new Uint8Array(received);
  let offset = 0;
  for (const chunk of chunks) {
    result.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return result;
}

function validateCapabilities(value: unknown): string[] {
  if (
    !Array.isArray(value) ||
    value.length > 32 ||
    value.some((capability) => typeof capability !== "string" || capability.length > 253)
  ) {
    throw new PluginCatalogError("Capabilities sind ungültig");
  }
  const capabilities = value as string[];
  if (capabilities.includes("none")) {
    if (capabilities.length !== 1) {
      throw new PluginCatalogError("\"none\" darf nicht mit anderen Capabilities kombiniert werden");
    }
    return ["none"];
  }
  const seen = new Set<string>();
  for (const capability of capabilities) {
    if (
      !SUPPORTED_CAPABILITIES.has(capability) &&
      !validNetworkCapability(capability) &&
      !validBridgeCapability(capability)
    ) {
      throw new PluginCatalogError(`Capability ${capability} ist ungültig`);
    }
    if (seen.has(capability)) {
      throw new PluginCatalogError(`Capability ${capability} ist doppelt`);
    }
    seen.add(capability);
  }
  return capabilities;
}

function validNetworkCapability(value: string): boolean {
  if (!value.startsWith("net:")) return false;
  const host = value.slice(4);
  if (
    !host ||
    host === "*" ||
    host.trim() !== host ||
    host !== host.toLowerCase() ||
    host.length > 253 ||
    /[:/\\@?*#]/.test(host) ||
    host.endsWith(".")
  ) {
    return false;
  }
  if (/^\d+\.\d+\.\d+\.\d+$/.test(host)) {
    return host.split(".").every((part) => Number(part) >= 0 && Number(part) <= 255);
  }
  return host.split(".").every(
    (label) =>
      label.length > 0 &&
      label.length <= 63 &&
      /^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?$/.test(label),
  );
}

function validBridgeCapability(value: string): boolean {
  if (!value.startsWith("app-bridge:")) return false;
  const name = value.slice("app-bridge:".length);
  return (
    name.length > 0 &&
    name === name.toLowerCase() &&
    !/^\d/.test(name) &&
    /^[A-Za-z0-9_-]+$/.test(name)
  );
}

function validateSemVer(version: string): void {
  const match = SEMVER_PATTERN.exec(version);
  if (!match) {
    throw new PluginCatalogError("Plugin-Version ist kein gültiges SemVer");
  }
  const pre = match[4]?.split(".") ?? [];
  if (pre.some((part) => /^\d+$/.test(part) && part.length > 1 && part.startsWith("0"))) {
    throw new PluginCatalogError("Prerelease-Zahl enthält eine führende Null");
  }
}

function semverParts(version: string): { core: [number, number, number]; pre?: string[] } {
  validateSemVer(version);
  const match = SEMVER_PATTERN.exec(version)!;
  const core: [number, number, number] = [
    Number(match[1]),
    Number(match[2]),
    Number(match[3]),
  ];
  if (!core.every(Number.isSafeInteger)) {
    throw new PluginCatalogError("SemVer-Zahl ist zu groß");
  }
  return { core, pre: match[4]?.split(".") };
}

function decodePublicKey(value: string): Buffer | null {
  try {
    const bytes = Buffer.from(value, "base64");
    return bytes.length === 32 && bytes.toString("base64") === value ? bytes : null;
  } catch {
    return null;
  }
}

function requiredString(value: unknown, field: string, max: number): string {
  if (typeof value !== "string" || value.length > max || value.includes("\u0000")) {
    throw new PluginCatalogError(`${field} ist ungültig`);
  }
  return value;
}

function releaseName(value: unknown, plugin: PluginIndexEntry): string {
  if (value === null) return `${plugin.name} v${plugin.version}`;
  const name = requiredString(value, "release.name", 200);
  if (/[\u0000-\u0008\u000b\u000c\u000e-\u001f]/.test(name)) {
    throw new PluginCatalogError("Release-Name ist ungültig");
  }
  return name.trim() || `${plugin.name} v${plugin.version}`;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function identity(id: string, version: string): string {
  return `${id}@${version}`;
}

function sameEntry(left: PluginIndexEntry, right: PluginIndexEntry): boolean {
  return (
    JSON.stringify(left) === JSON.stringify(right) &&
    left.capabilities.every((capability, index) => capability === right.capabilities[index])
  );
}

function tagIdentity(tag: string): { id: string; version: string } | null {
  if (tag.length > 160) return null;
  const marker = tag.lastIndexOf("-v");
  if (marker <= 0) return null;
  const id = tag.slice(0, marker);
  const version = tag.slice(marker + 2);
  if (!ID_PATTERN.test(id)) return null;
  try {
    validateSemVer(version);
  } catch {
    return null;
  }
  return { id, version };
}

function releasePageUrl(repository: string, tag: string): string {
  return `https://github.com/${repository}/releases/tag/${encodeURIComponent(tag)}`;
}

function publicGitHubError(error: unknown, fallback: string): string {
  if (error instanceof PluginCatalogError) return error.message;
  return fallback;
}
