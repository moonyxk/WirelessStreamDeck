import { describe, expect, it } from "vitest";

import {
  PluginPackageError,
  requireOfficialPluginPackage,
  verifyPluginPackage,
} from "../lib/plugin-package";

import { pluginFixture } from "./plugin-fixture";

describe("plugin package verification", () => {
  it("verifies hashes, manifests, component format and official Ed25519 signature", () => {
    const fixture = pluginFixture();
    const verified = requireOfficialPluginPackage(fixture.package, [fixture.publicKey]);
    expect(verified).toMatchObject({
      id: "sample",
      name: "Sample Plugin",
      version: "1.2.3",
      capabilities: ["storage"],
      signature: {
        kind: "official",
        key: fixture.entry.signature_key,
      },
    });
  });

  it("rejects a valid archive with a wrong package hash", () => {
    const fixture = pluginFixture({ wrongHash: true });
    expect(() => verifyPluginPackage(fixture.package)).toThrow(/SHA-256/);
  });

  it("rejects a malformed Ed25519 signature", () => {
    const fixture = pluginFixture({ corruptSignature: true });
    expect(() => verifyPluginPackage(fixture.package)).toThrow(/Signatur/);
  });

  it("blocks official upload classification without a configured key", () => {
    const fixture = pluginFixture();
    expect(() => requireOfficialPluginPackage(fixture.package, [])).toThrow(
      /WSD_PLUGIN_PUBKEY/,
    );
  });

  it("rejects unexpected traversal entries and oversized archives", () => {
    const traversal = pluginFixture({
      extraEntries: [["../outside", Buffer.from("no")]],
    });
    expect(() => verifyPluginPackage(traversal.package)).toThrow(/Unerwarteter ZIP/);
    expect(() =>
      verifyPluginPackage(pluginFixture().package, { maximumBytes: 10 }),
    ).toThrow(PluginPackageError);
  });

  it("rejects ZIP symlinks and declared decompression bombs", () => {
    const symlink = Buffer.from(pluginFixture().package);
    markCentralEntry(symlink, "plugin.wasm", (0o120777 << 16) >>> 0);
    expect(() => verifyPluginPackage(symlink)).toThrow(/Symlink/);

    const bomb = Buffer.from(pluginFixture().package);
    markCentralEntry(bomb, "plugin.wasm", undefined, 20 * 1024 * 1024 + 1);
    expect(() => verifyPluginPackage(bomb)).toThrow(/übergroße Einträge/);
  });
});

function markCentralEntry(
  bytes: Buffer,
  name: string,
  unixMode?: number,
  uncompressedSize?: number,
): void {
  const signature = Buffer.from([0x50, 0x4b, 0x01, 0x02]);
  let cursor = 0;
  while ((cursor = bytes.indexOf(signature, cursor)) >= 0) {
    const nameLength = bytes.readUInt16LE(cursor + 28);
    if (
      bytes
        .subarray(cursor + 46, cursor + 46 + nameLength)
        .toString("utf8") === name
    ) {
      if (unixMode !== undefined) {
        bytes.writeUInt16LE(3 << 8, cursor + 4);
        bytes.writeUInt32LE(unixMode, cursor + 38);
      }
      if (uncompressedSize !== undefined) {
        bytes.writeUInt32LE(uncompressedSize, cursor + 24);
      }
      return;
    }
    cursor += 4;
  }
  throw new Error(`central entry ${name} not found`);
}
