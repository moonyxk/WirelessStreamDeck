import { Buffer } from "node:buffer";
import { createHash, createPublicKey, verify as verifySignature } from "node:crypto";
import { inflateRawSync } from "node:zlib";
import { parse as parseToml, type TomlTable } from "smol-toml";

import { PluginPublicKeyError, trustedPluginPublicKeys } from "./plugin-keys";
import {
  MAX_PLUGIN_ARCHIVE_BYTES,
  compareSemVer,
  type PluginIndexEntry,
} from "./plugins";

const PACKAGE_MANIFEST = "wsd-package.toml";
const PLUGIN_MANIFEST = "plugin.toml";
const COMPONENT = "plugin.wasm";
const ICON = "icon.png";
const SIGNATURE = "signature.json";
const ALLOWED_ENTRIES = new Set([
  PACKAGE_MANIFEST,
  PLUGIN_MANIFEST,
  COMPONENT,
  ICON,
  SIGNATURE,
]);
const REQUIRED_ENTRIES = [PACKAGE_MANIFEST, PLUGIN_MANIFEST, COMPONENT] as const;
const MAX_MANIFEST_BYTES = 1024 * 1024;
const MAX_COMPONENT_BYTES = 16 * 1024 * 1024;
const MAX_ICON_BYTES = 4 * 1024 * 1024;
const MAX_SIGNATURE_BYTES = 64 * 1024;
const MAX_TOTAL_UNCOMPRESSED_BYTES = MAX_PLUGIN_ARCHIVE_BYTES;
const UTF8 = new TextDecoder("utf-8", { fatal: true });
const ED25519_SPKI_PREFIX = Buffer.from("302a300506032b6570032100", "hex");
const LOCAL_HEADER = 0x04034b50;
const CENTRAL_HEADER = 0x02014b50;
const END_OF_CENTRAL_DIRECTORY = 0x06054b50;

export type PluginSignatureStatus =
  | { kind: "official"; key: string }
  | { kind: "foreign"; key: string }
  | { kind: "unsigned"; key: null };

export interface VerifiedPluginPackage {
  id: string;
  name: string;
  version: string;
  capabilities: string[];
  archive_sha256: string;
  signature: PluginSignatureStatus;
  icon: Buffer | null;
}

export interface VerifyPluginPackageOptions {
  trustedPublicKeys?: Buffer[];
  maximumBytes?: number;
}

export class PluginPackageError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "PluginPackageError";
  }
}

export function parseTrustedPublicKeys(input: string | undefined): Buffer[] {
  try {
    return trustedPluginPublicKeys(input);
  } catch (error) {
    if (error instanceof PluginPublicKeyError) {
      throw new PluginPackageError(error.message);
    }
    throw error;
  }
}

export function requireOfficialPluginPackage(
  bytes: Uint8Array,
  trustedPublicKeys: Buffer[],
  options: Omit<VerifyPluginPackageOptions, "trustedPublicKeys"> = {},
): VerifiedPluginPackage {
  if (trustedPublicKeys.length === 0) {
    throw new PluginPackageError(
      "Offizielle Veröffentlichung ist gesperrt: WSD_PLUGIN_PUBKEY ist nicht konfiguriert",
    );
  }
  const verified = verifyPluginPackage(bytes, {
    ...options,
    trustedPublicKeys,
  });
  if (verified.signature.kind !== "official") {
    throw new PluginPackageError(
      verified.signature.kind === "unsigned"
        ? "Das Paket ist nicht signiert"
        : "Das Paket ist nicht mit einem offiziellen WSD-Schlüssel signiert",
    );
  }
  return verified;
}

export function verifyPluginPackage(
  input: Uint8Array,
  options: VerifyPluginPackageOptions = {},
): VerifiedPluginPackage {
  const bytes = Buffer.from(input.buffer, input.byteOffset, input.byteLength);
  const maximumBytes = options.maximumBytes ?? MAX_PLUGIN_ARCHIVE_BYTES;
  if (maximumBytes > MAX_PLUGIN_ARCHIVE_BYTES || maximumBytes <= 0) {
    throw new PluginPackageError("Interner Größenwert ist ungültig");
  }
  if (bytes.length === 0 || bytes.length > maximumBytes) {
    throw new PluginPackageError(`Plugin-Paket überschreitet ${maximumBytes} Byte`);
  }
  const archive = readArchive(bytes);
  for (const required of REQUIRED_ENTRIES) {
    if (!archive.has(required)) {
      throw new PluginPackageError(`Plugin-Paket enthält ${required} nicht`);
    }
  }
  const packageToml = archive.get(PACKAGE_MANIFEST)!;
  const pluginToml = archive.get(PLUGIN_MANIFEST)!;
  const component = archive.get(COMPONENT)!;
  const icon = archive.get(ICON) ?? null;
  const packageManifest = parsePackageManifest(packageToml);
  const manifest = parsePluginManifest(pluginToml);
  if (
    packageManifest.id !== manifest.id ||
    packageManifest.version !== manifest.version ||
    manifest.component !== COMPONENT
  ) {
    throw new PluginPackageError(
      "wsd-package.toml und plugin.toml beschreiben unterschiedliche Pakete",
    );
  }
  verifyHash(PLUGIN_MANIFEST, pluginToml, packageManifest.files.plugin_toml);
  verifyHash(COMPONENT, component, packageManifest.files.plugin_wasm);
  if (icon && packageManifest.files.icon_png) {
    verifyHash(ICON, icon, packageManifest.files.icon_png);
    verifyIcon(icon);
  } else if (icon || packageManifest.files.icon_png) {
    throw new PluginPackageError("icon.png und sein Manifest-Hash stimmen nicht überein");
  }
  verifyComponent(component);

  const signatureBytes = archive.get(SIGNATURE);
  const signature = verifyPackageSignature(
    packageToml,
    signatureBytes,
    options.trustedPublicKeys ?? [],
  );
  return {
    id: manifest.id,
    name: manifest.name,
    version: manifest.version,
    capabilities: manifest.capabilities,
    archive_sha256: sha256Hex(bytes),
    signature,
    icon,
  };
}

export function pluginEntryFromPackage(
  packageBytes: Uint8Array,
  verified: VerifiedPluginPackage,
  repository: string,
  description: string,
): PluginIndexEntry {
  if (verified.signature.kind !== "official") {
    throw new PluginPackageError("Nur offiziell signierte Pakete dürfen veröffentlicht werden");
  }
  const cleanDescription = description.trim();
  if (cleanDescription.length > 4000 || /[\u0000-\u0008\u000b\u000c\u000e-\u001f]/.test(cleanDescription)) {
    throw new PluginPackageError("Beschreibung ist zu lang oder enthält Steuerzeichen");
  }
  const tag = `${verified.id}-v${verified.version}`;
  const encodedTag = encodeURIComponent(tag);
  const base = `https://github.com/${repository}/releases/download/${encodedTag}`;
  return {
    id: verified.id,
    name: verified.name,
    version: verified.version,
    description: cleanDescription,
    capabilities: verified.capabilities,
    size: packageBytes.byteLength,
    sha256: verified.archive_sha256,
    signature_key: verified.signature.key,
    download_url: `${base}/${encodeURIComponent(`${verified.id}-${verified.version}.wsd`)}`,
    icon_url: verified.icon
      ? `${base}/${encodeURIComponent(`${verified.id}-${verified.version}.png`)}`
      : null,
  };
}

function readArchive(bytes: Buffer): Map<string, Buffer> {
  const directory = readCentralDirectory(bytes);
  const seenRanges: Array<[number, number]> = [];
  const result = new Map<string, Buffer>();
  let totalUncompressed = 0;
  for (const entry of directory.entries) {
    if (!ALLOWED_ENTRIES.has(entry.name)) {
      throw new PluginPackageError(`Unerwarteter ZIP-Eintrag: ${entry.name}`);
    }
    if (result.has(entry.name)) {
      throw new PluginPackageError(`Doppelter ZIP-Eintrag: ${entry.name}`);
    }
    const contents = readEntry(bytes, entry, directory.offset);
    const limit = entryLimit(entry.name);
    if (entry.uncompressedSize > limit || contents.length > limit) {
      throw new PluginPackageError(`ZIP-Eintrag ${entry.name} ist zu groß`);
    }
    totalUncompressed += contents.length;
    if (totalUncompressed > MAX_TOTAL_UNCOMPRESSED_BYTES) {
      throw new PluginPackageError("Das entpackte Plugin-Archiv ist größer als 20 MiB");
    }
    if (crc32(contents) !== entry.crc32) {
      throw new PluginPackageError(`CRC32-Fehler bei ${entry.name}`);
    }
    if (
      seenRanges.some(
        ([start, end]) =>
          entry.localOffset < end && entry.dataEnd > start,
      )
    ) {
      throw new PluginPackageError("ZIP-Einträge überlappen sich");
    }
    seenRanges.push([entry.localOffset, entry.dataEnd]);
    result.set(entry.name, contents);
  }
  if (directory.entries.length > 5 || result.size !== directory.entries.length) {
    throw new PluginPackageError("ZIP-Eintragszahl ist ungültig");
  }
  return result;
}

interface ZipEntry {
  name: string;
  flags: number;
  method: number;
  crc32: number;
  compressedSize: number;
  uncompressedSize: number;
  localOffset: number;
  dataEnd: number;
}

function readCentralDirectory(bytes: Buffer): { entries: ZipEntry[]; offset: number } {
  if (bytes.length < 22) throw new PluginPackageError("Plugin-Paket ist kein ZIP");
  const signature = Buffer.from([0x50, 0x4b, 0x05, 0x06]);
  const lastPossible = Math.max(0, bytes.length - 65_557);
  let end = bytes.lastIndexOf(signature);
  while (end >= lastPossible && end + 22 <= bytes.length) {
    const commentLength = bytes.readUInt16LE(end + 20);
    if (end + 22 + commentLength === bytes.length) break;
    end = bytes.lastIndexOf(signature, end - 1);
  }
  if (end < lastPossible || end < 0) {
    throw new PluginPackageError("ZIP-Endverzeichnis fehlt");
  }
  const disk = bytes.readUInt16LE(end + 4);
  const directoryDisk = bytes.readUInt16LE(end + 6);
  const entriesOnDisk = bytes.readUInt16LE(end + 8);
  const entryCount = bytes.readUInt16LE(end + 10);
  const directorySize = bytes.readUInt32LE(end + 12);
  const directoryOffset = bytes.readUInt32LE(end + 16);
  if (
    disk !== 0 ||
    directoryDisk !== 0 ||
    entriesOnDisk !== entryCount ||
    entryCount === 0xffff ||
    entryCount > 5 ||
    directorySize === 0xffffffff ||
    directoryOffset === 0xffffffff ||
    directoryOffset + directorySize !== end
  ) {
    throw new PluginPackageError("Mehrteilige oder ungewöhnliche ZIP-Struktur ist gesperrt");
  }
  const entries: ZipEntry[] = [];
  let cursor = directoryOffset;
  for (let index = 0; index < entryCount; index += 1) {
    if (cursor + 46 > end || bytes.readUInt32LE(cursor) !== CENTRAL_HEADER) {
      throw new PluginPackageError("Zentrales ZIP-Verzeichnis ist beschädigt");
    }
    const versionMadeBy = bytes.readUInt16LE(cursor + 4);
    const flags = bytes.readUInt16LE(cursor + 8);
    const method = bytes.readUInt16LE(cursor + 10);
    const crc = bytes.readUInt32LE(cursor + 16);
    const compressedSize = bytes.readUInt32LE(cursor + 20);
    const uncompressedSize = bytes.readUInt32LE(cursor + 24);
    const nameLength = bytes.readUInt16LE(cursor + 28);
    const extraLength = bytes.readUInt16LE(cursor + 30);
    const commentLength = bytes.readUInt16LE(cursor + 32);
    const diskStart = bytes.readUInt16LE(cursor + 34);
    const externalAttributes = bytes.readUInt32LE(cursor + 38);
    const localOffset = bytes.readUInt32LE(cursor + 42);
    const next = cursor + 46 + nameLength + extraLength + commentLength;
    if (next > end || diskStart !== 0) {
      throw new PluginPackageError("ZIP-Zentralverzeichnis ist beschädigt");
    }
    if (
      compressedSize === 0xffffffff ||
      uncompressedSize === 0xffffffff ||
      localOffset === 0xffffffff ||
      compressedSize > MAX_PLUGIN_ARCHIVE_BYTES ||
      uncompressedSize > MAX_PLUGIN_ARCHIVE_BYTES
    ) {
      throw new PluginPackageError("ZIP64 oder übergroße Einträge sind gesperrt");
    }
    if ((flags & 0x0001) !== 0 || (flags & 0x0040) !== 0) {
      throw new PluginPackageError("Verschlüsselte ZIP-Einträge sind gesperrt");
    }
    if (method !== 0 && method !== 8) {
      throw new PluginPackageError("Nicht unterstützte ZIP-Kompression");
    }
    if (flags & ~(0x0006 | 0x0008 | 0x0800)) {
      throw new PluginPackageError("Ungewöhnliche ZIP-Flags sind gesperrt");
    }
    const nameBytes = bytes.subarray(cursor + 46, cursor + 46 + nameLength);
    if (nameLength === 0 || (flags & 0x0800 ? false : nameBytes.some((byte) => byte > 0x7f))) {
      throw new PluginPackageError("ZIP-Dateiname ist ungültig kodiert");
    }
    const name = decodeZipName(nameBytes);
    if (name.includes("\\") || name.includes("\u0000") || name.endsWith("/")) {
      throw new PluginPackageError(`Unsicherer ZIP-Pfad: ${name}`);
    }
    const unixMode = versionMadeBy >>> 8 === 3 ? externalAttributes >>> 16 : 0;
    const fileType = unixMode & 0o170000;
    if (fileType === 0o120000 || fileType === 0o040000) {
      throw new PluginPackageError(`ZIP-Symlink oder Verzeichnis: ${name}`);
    }
    entries.push({
      name,
      flags,
      method,
      crc32: crc,
      compressedSize,
      uncompressedSize,
      localOffset,
      dataEnd: 0,
    });
    cursor = next;
  }
  if (cursor !== end) {
    throw new PluginPackageError("ZIP-Zentralverzeichnis enthält unbekannte Daten");
  }
  return { entries, offset: directoryOffset };
}

function readEntry(bytes: Buffer, entry: ZipEntry, directoryOffset: number): Buffer {
  const offset = entry.localOffset;
  if (
    offset + 30 > directoryOffset ||
    offset + 30 > bytes.length ||
    bytes.readUInt32LE(offset) !== LOCAL_HEADER
  ) {
    throw new PluginPackageError(`Lokaler ZIP-Header fehlt: ${entry.name}`);
  }
  const flags = bytes.readUInt16LE(offset + 6);
  const method = bytes.readUInt16LE(offset + 8);
  const nameLength = bytes.readUInt16LE(offset + 26);
  const extraLength = bytes.readUInt16LE(offset + 28);
  const dataOffset = offset + 30 + nameLength + extraLength;
  if (
    flags !== entry.flags ||
    method !== entry.method ||
    dataOffset > directoryOffset ||
    dataOffset + entry.compressedSize > directoryOffset
  ) {
    throw new PluginPackageError(`Lokaler ZIP-Header ist inkonsistent: ${entry.name}`);
  }
  const localName = decodeZipName(bytes.subarray(offset + 30, offset + 30 + nameLength));
  if (localName !== entry.name) {
    throw new PluginPackageError(`ZIP-Dateiname ist inkonsistent: ${entry.name}`);
  }
  if ((flags & 0x0008) === 0) {
    const localCrc = bytes.readUInt32LE(offset + 14);
    const localCompressed = bytes.readUInt32LE(offset + 18);
    const localUncompressed = bytes.readUInt32LE(offset + 22);
    if (
      localCrc !== entry.crc32 ||
      localCompressed !== entry.compressedSize ||
      localUncompressed !== entry.uncompressedSize
    ) {
      throw new PluginPackageError(`ZIP-Größen sind inkonsistent: ${entry.name}`);
    }
  }
  entry.dataEnd = dataOffset + entry.compressedSize;
  const compressed = bytes.subarray(dataOffset, entry.dataEnd);
  if (entry.uncompressedSize === 0 && entry.compressedSize > 64 * 1024) {
    throw new PluginPackageError("Leerer ZIP-Eintrag ist komprimiert zu groß");
  }
  let contents: Buffer;
  try {
    contents =
      method === 0
        ? Buffer.from(compressed)
        : inflateRawSync(compressed, {
            maxOutputLength: entry.uncompressedSize + 1,
          });
  } catch {
    throw new PluginPackageError(`ZIP-Eintrag ${entry.name} kann nicht entpackt werden`);
  }
  if (contents.length !== entry.uncompressedSize) {
    throw new PluginPackageError(`ZIP-Größe stimmt für ${entry.name} nicht`);
  }
  return contents;
}

interface PackageManifest {
  format: number;
  id: string;
  version: string;
  files: {
    plugin_toml: string;
    plugin_wasm: string;
    icon_png?: string;
  };
}

interface PluginManifest {
  id: string;
  name: string;
  version: string;
  component: string;
  capabilities: string[];
}

function parsePackageManifest(bytes: Buffer): PackageManifest {
  const value = parseTomlTable(bytes, PACKAGE_MANIFEST);
  assertKeys(value, ["format", "id", "version", "files"], PACKAGE_MANIFEST);
  if (
    value.format !== 1 ||
    typeof value.id !== "string" ||
    typeof value.version !== "string" ||
    !isRecord(value.files)
  ) {
    throw new PluginPackageError("wsd-package.toml ist ungültig");
  }
  assertKeys(
    value.files,
    ["plugin.toml", "plugin.wasm", "icon.png"],
    "wsd-package.toml.files",
    ["plugin.toml", "plugin.wasm"],
  );
  validateId(value.id, "Plugin-ID");
  validateSemVer(value.version);
  const pluginToml = requiredHash(value.files["plugin.toml"]);
  const pluginWasm = requiredHash(value.files["plugin.wasm"]);
  const icon = value.files["icon.png"];
  if (icon !== undefined && (typeof icon !== "string" || !hashPattern(icon))) {
    throw new PluginPackageError("icon.png-Hash ist ungültig");
  }
  return {
    format: 1,
    id: value.id,
    version: value.version,
    files: {
      plugin_toml: pluginToml,
      plugin_wasm: pluginWasm,
      ...(typeof icon === "string" ? { icon_png: icon } : {}),
    },
  };
}

function parsePluginManifest(bytes: Buffer): PluginManifest {
  const value = parseTomlTable(bytes, PLUGIN_MANIFEST);
  assertKeys(
    value,
    [
      "id",
      "name",
      "version",
      "component",
      "capabilities",
      "status_interval_ms",
      "actions",
    ],
    PLUGIN_MANIFEST,
  );
  const id = typeof value.id === "string" ? value.id : "";
  const name = typeof value.name === "string" ? value.name : "";
  const version = typeof value.version === "string" ? value.version : "0.0.0";
  const component = typeof value.component === "string" ? value.component : COMPONENT;
  const capabilities =
    value.capabilities === undefined
      ? []
      : parseCapabilityArray(value.capabilities);
  const actions = value.actions === undefined ? [] : value.actions;
  if (!Array.isArray(actions)) {
    throw new PluginPackageError("plugin.toml actions ist ungültig");
  }
  validateId(id, "Plugin-ID");
  if (!name.trim() || name.length > 160) {
    throw new PluginPackageError("Plugin-Name ist ungültig");
  }
  validateSemVer(version);
  if (component !== COMPONENT) throw new PluginPackageError(`Komponente muss ${COMPONENT} heißen`);
  if (
    value.status_interval_ms !== undefined &&
    (!safeInteger(value.status_interval_ms) || value.status_interval_ms < 500)
  ) {
    throw new PluginPackageError("status_interval_ms muss mindestens 500 sein");
  }
  const actionIds = new Set<string>();
  for (const action of actions) {
    if (!isRecord(action)) throw new PluginPackageError("Plugin-Aktion ist ungültig");
    assertKeys(
      action,
      ["id", "name", "description", "settings_schema"],
      "plugin action",
    );
    const actionId = typeof action.id === "string" ? action.id : "";
    const actionName = typeof action.name === "string" ? action.name.trim() : "";
    validateId(actionId, "Aktions-ID");
    if (!actionName || actionIds.has(actionId)) {
      throw new PluginPackageError("Plugin-Aktion ist leer oder doppelt");
    }
    actionIds.add(actionId);
    if (action.description !== undefined && typeof action.description !== "string") {
      throw new PluginPackageError("Aktionsbeschreibung ist ungültig");
    }
    if (!isJsonValue(action.settings_schema ?? {})) {
      throw new PluginPackageError("settings_schema ist kein JSON-Wert");
    }
  }
  return { id, name, version, component, capabilities };
}

function parseTomlTable(bytes: Buffer, name: string): TomlTable {
  if (bytes.length > MAX_MANIFEST_BYTES) {
    throw new PluginPackageError(`${name} ist zu groß`);
  }
  try {
    const parsed = parseToml(UTF8.decode(bytes));
    if (!isRecord(parsed)) throw new Error("not a table");
    return parsed as TomlTable;
  } catch {
    throw new PluginPackageError(`${name} ist kein gültiges TOML`);
  }
}

function verifyPackageSignature(
  packageToml: Buffer,
  bytes: Buffer | undefined,
  trustedKeys: Buffer[],
): PluginSignatureStatus {
  if (!bytes) return { kind: "unsigned", key: null };
  let parsed: unknown;
  try {
    parsed = JSON.parse(bytes.toString("utf8"));
  } catch {
    throw new PluginPackageError("signature.json ist kein gültiges JSON");
  }
  if (
    !isRecord(parsed) ||
    Object.keys(parsed).sort().join(",") !== "key,sig" ||
    typeof parsed.key !== "string" ||
    typeof parsed.sig !== "string"
  ) {
    throw new PluginPackageError("signature.json hat ein ungültiges Schema");
  }
  const key = decodeBase64(parsed.key, 32, "Signaturschlüssel");
  const signature = decodeBase64(parsed.sig, 64, "Ed25519-Signatur");
  let publicKey;
  try {
    publicKey = createPublicKey({
      key: Buffer.concat([ED25519_SPKI_PREFIX, key]),
      format: "der",
      type: "spki",
    });
  } catch {
    throw new PluginPackageError("Ed25519-Schlüssel ist ungültig");
  }
  if (!verifySignature(null, packageToml, publicKey, signature)) {
    throw new PluginPackageError("Ed25519-Signatur passt nicht zu wsd-package.toml");
  }
  const encoded = key.toString("base64");
  return trustedKeys.some((trusted) => trusted.equals(key))
    ? { kind: "official", key: encoded }
    : { kind: "foreign", key: encoded };
}

function parseCapabilityArray(value: unknown): string[] {
  if (
    !Array.isArray(value) ||
    value.length > 32 ||
    value.some((item) => typeof item !== "string" || item.length > 253)
  ) {
    throw new PluginPackageError("Capabilities sind ungültig");
  }
  const capabilities = value as string[];
  if (capabilities.includes("none")) {
    if (capabilities.length !== 1) {
      throw new PluginPackageError("\"none\" darf nicht kombiniert werden");
    }
    return ["none"];
  }
  const seen = new Set<string>();
  for (const capability of capabilities) {
    if (
      !["input", "storage"].includes(capability) &&
      !validNetworkCapability(capability) &&
      !validBridgeCapability(capability)
    ) {
      throw new PluginPackageError(`Capability ${capability} ist ungültig`);
    }
    if (seen.has(capability)) {
      throw new PluginPackageError(`Capability ${capability} ist doppelt`);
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
    host.includes("*") ||
    host.trim() !== host ||
    host.toLowerCase() !== host ||
    /[:/\\@?#]/.test(host) ||
    host.endsWith(".") ||
    host.length > 253
  ) {
    return false;
  }
  if (/^\d+\.\d+\.\d+\.\d+$/.test(host)) {
    return host.split(".").every((part) => Number(part) <= 255);
  }
  return host
    .split(".")
    .every(
      (label) =>
        label.length > 0 &&
        label.length <= 63 &&
        /^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?$/.test(label),
    );
}

function validBridgeCapability(value: string): boolean {
  if (!value.startsWith("app-bridge:")) return false;
  const name = value.slice(11);
  return (
    /^[A-Za-z0-9_-]+$/.test(name) &&
    name.length > 0 &&
    name.toLowerCase() === name &&
    !/^\d/.test(name)
  );
}

function verifyComponent(component: Buffer): void {
  if (
    component.length < 8 ||
    component[0] !== 0x00 ||
    component[1] !== 0x61 ||
    component[2] !== 0x73 ||
    component[3] !== 0x6d ||
    component.readUInt32LE(4) !== 0x0001000d
  ) {
    throw new PluginPackageError("plugin.wasm ist keine WASI-Komponente");
  }
}

function verifyIcon(icon: Buffer): void {
  const png = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  if (
    icon.length < 24 ||
    !icon.subarray(0, 8).equals(png) ||
    icon.subarray(12, 16).toString("ascii") !== "IHDR" ||
    icon.readUInt32BE(16) !== 256 ||
    icon.readUInt32BE(20) !== 256
  ) {
    throw new PluginPackageError("icon.png muss ein 256 × 256 PNG sein");
  }
}

function verifyHash(name: string, contents: Buffer, expected: string): void {
  const digest = sha256Hex(contents);
  if (!hashPattern(expected) || digest !== expected) {
    throw new PluginPackageError(`SHA-256 von ${name} stimmt nicht`);
  }
}

function sha256Hex(bytes: Uint8Array): string {
  return createHash("sha256").update(bytes).digest("hex");
}

function requiredHash(value: unknown): string {
  if (typeof value !== "string" || !hashPattern(value)) {
    throw new PluginPackageError("Paket-Hash ist ungültig");
  }
  return value;
}

function hashPattern(value: string): boolean {
  return /^[0-9a-f]{64}$/.test(value);
}

function validateId(value: string, label: string): void {
  if (!value || !/^[A-Za-z0-9_-]+$/.test(value) || value.length > 100) {
    throw new PluginPackageError(`${label} ist ungültig`);
  }
}

function validateSemVer(version: string): void {
  if (version.length > 100) throw new PluginPackageError("Plugin-Version ist zu lang");
  try {
    compareSemVer(version, version);
  } catch {
    throw new PluginPackageError("Plugin-Version ist kein gültiges SemVer");
  }
}

function assertKeys(
  value: Record<string, unknown>,
  allowed: string[],
  location: string,
  required: string[] = [],
): void {
  const allowedSet = new Set(allowed);
  for (const key of Object.keys(value)) {
    if (!allowedSet.has(key)) {
      throw new PluginPackageError(`${location} enthält das unbekannte Feld ${key}`);
    }
  }
  for (const key of required) {
    if (!(key in value)) {
      throw new PluginPackageError(`${location} enthält ${key} nicht`);
    }
  }
}

function decodeBase64(value: string, length: number, label: string): Buffer {
  if (value.length > 256) throw new PluginPackageError(`${label} ist zu lang`);
  let bytes: Buffer;
  try {
    bytes = Buffer.from(value, "base64");
  } catch {
    throw new PluginPackageError(`${label} ist kein Base64`);
  }
  if (bytes.length !== length || bytes.toString("base64") !== value) {
    throw new PluginPackageError(`${label} ist ungültig`);
  }
  return bytes;
}

function decodeZipName(bytes: Buffer): string {
  try {
    return UTF8.decode(bytes);
  } catch {
    throw new PluginPackageError("ZIP-Dateiname ist kein gültiges UTF-8");
  }
}

function entryLimit(name: string): number {
  switch (name) {
    case PACKAGE_MANIFEST:
    case PLUGIN_MANIFEST:
      return MAX_MANIFEST_BYTES;
    case COMPONENT:
      return MAX_COMPONENT_BYTES;
    case ICON:
      return MAX_ICON_BYTES;
    case SIGNATURE:
      return MAX_SIGNATURE_BYTES;
    default:
      throw new PluginPackageError(`Unbekannter ZIP-Eintrag: ${name}`);
  }
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function safeInteger(value: unknown): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value >= 0;
}

function isJsonValue(value: unknown): boolean {
  if (value === null || typeof value === "string" || typeof value === "boolean") return true;
  if (typeof value === "number") return Number.isFinite(value);
  if (Array.isArray(value)) return value.every(isJsonValue);
  if (!isRecord(value)) return false;
  return Object.values(value).every(isJsonValue);
}

function crc32(bytes: Uint8Array): number {
  let crc = 0xffffffff;
  for (const byte of bytes) {
    crc ^= byte;
    for (let bit = 0; bit < 8; bit += 1) {
      crc = (crc >>> 1) ^ (0xedb88320 & -(crc & 1));
    }
  }
  return (crc ^ 0xffffffff) >>> 0;
}
