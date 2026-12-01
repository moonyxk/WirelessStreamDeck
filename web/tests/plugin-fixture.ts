import { Buffer } from "node:buffer";
import {
  createHash,
  generateKeyPairSync,
  sign,
  type KeyObject,
} from "node:crypto";

import type { PluginIndexEntry } from "../lib/plugins";

const LOCAL_HEADER = Buffer.from([0x50, 0x4b, 0x03, 0x04]);
const CENTRAL_HEADER = Buffer.from([0x50, 0x4b, 0x01, 0x02]);
const END_HEADER = Buffer.from([0x50, 0x4b, 0x05, 0x06]);

export interface PluginFixture {
  package: Buffer;
  entry: PluginIndexEntry;
  publicKey: Buffer;
  privateKey: KeyObject;
}

export function pluginFixture(
  options: {
    corruptSignature?: boolean;
    wrongHash?: boolean;
    extraEntries?: Array<[string, Buffer]>;
  } = {},
): PluginFixture {
  const { publicKey, privateKey } = generateKeyPairSync("ed25519");
  const publicRaw = publicKey
    .export({ format: "der", type: "spki" })
    .subarray(-32);
  const pluginToml = Buffer.from(
    [
      'id = "sample"',
      'name = "Sample Plugin"',
      'version = "1.2.3"',
      'component = "plugin.wasm"',
      'capabilities = ["storage"]',
      "",
    ].join("\n"),
    "utf8",
  );
  const component = Buffer.from([
    0x00,
    0x61,
    0x73,
    0x6d,
    0x0d,
    0x00,
    0x01,
    0x00,
  ]);
  const packageToml = Buffer.from(
    [
      "format = 1",
      'id = "sample"',
      'version = "1.2.3"',
      "",
      "[files]",
      `"plugin.toml" = "${sha256(pluginToml)}"`,
      `"plugin.wasm" = "${options.wrongHash ? "0".repeat(64) : sha256(component)}"`,
      "",
    ].join("\n"),
    "utf8",
  );
  const signature = Buffer.from(sign(null, packageToml, privateKey));
  if (options.corruptSignature) signature[0] ^= 1;
  const signatureJson = Buffer.from(
    `${JSON.stringify(
      {
        key: publicRaw.toString("base64"),
        sig: signature.toString("base64"),
      },
      null,
      2,
    )}\n`,
    "utf8",
  );
  const files: Array<[string, Buffer]> = [
    ["wsd-package.toml", packageToml],
    ["plugin.toml", pluginToml],
    ["plugin.wasm", component],
    ["signature.json", signatureJson],
    ...(options.extraEntries ?? []),
  ];
  const packageBytes = zipStore(files);
  const repository = "moonyxk/wsd-plugins";
  const entry: PluginIndexEntry = {
    id: "sample",
    name: "Sample Plugin",
    version: "1.2.3",
    description: "Test plugin.",
    capabilities: ["storage"],
    size: packageBytes.length,
    sha256: sha256(packageBytes),
    signature_key: publicRaw.toString("base64"),
    download_url: `https://github.com/${repository}/releases/download/sample-v1.2.3/sample-1.2.3.wsd`,
    icon_url: null,
  };
  return { package: packageBytes, entry, publicKey: publicRaw, privateKey };
}

export function zipStore(files: Array<[string, Buffer]>): Buffer {
  const locals: Buffer[] = [];
  const centrals: Buffer[] = [];
  let offset = 0;
  for (const [name, contents] of files) {
    const nameBytes = Buffer.from(name, "utf8");
    const local = Buffer.alloc(30);
    LOCAL_HEADER.copy(local);
    local.writeUInt16LE(0x0800, 6);
    local.writeUInt16LE(0, 8);
    local.writeUInt32LE(crc32(contents), 14);
    local.writeUInt32LE(contents.length, 18);
    local.writeUInt32LE(contents.length, 22);
    local.writeUInt16LE(nameBytes.length, 26);
    const localPart = Buffer.concat([local, nameBytes, contents]);
    locals.push(localPart);

    const central = Buffer.alloc(46);
    CENTRAL_HEADER.copy(central);
    central.writeUInt16LE(3 << 8, 4);
    central.writeUInt16LE(0x0800, 8);
    central.writeUInt16LE(0, 10);
    central.writeUInt32LE(crc32(contents), 16);
    central.writeUInt32LE(contents.length, 20);
    central.writeUInt32LE(contents.length, 24);
    central.writeUInt16LE(nameBytes.length, 28);
    central.writeUInt32LE(0, 38);
    central.writeUInt32LE(offset, 42);
    centrals.push(Buffer.concat([central, nameBytes]));
    offset += localPart.length;
  }
  const centralDirectory = Buffer.concat(centrals);
  const end = Buffer.alloc(22);
  END_HEADER.copy(end);
  end.writeUInt16LE(files.length, 8);
  end.writeUInt16LE(files.length, 10);
  end.writeUInt32LE(centralDirectory.length, 12);
  end.writeUInt32LE(offset, 16);
  return Buffer.concat([...locals, centralDirectory, end]);
}

export function releaseAssets(entry: PluginIndexEntry) {
  const tag = `${entry.id}-v${entry.version}`;
  const index = Buffer.from(`${JSON.stringify([entry], null, 2)}\n`, "utf8");
  return [
    {
      name: `${entry.id}-${entry.version}.wsd`,
      state: "uploaded",
      size: entry.size,
      digest: `sha256:${entry.sha256}`,
      browser_download_url: entry.download_url,
    },
    {
      name: "index.json",
      state: "uploaded",
      size: index.length,
      digest: `sha256:${sha256(index)}`,
      browser_download_url: `https://github.com/moonyxk/wsd-plugins/releases/download/${tag}/index.json`,
    },
  ];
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

function sha256(bytes: Uint8Array): string {
  return createHash("sha256").update(bytes).digest("hex");
}
