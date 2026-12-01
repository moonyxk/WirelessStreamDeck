import { Buffer } from "node:buffer";

export class PluginPublicKeyError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "PluginPublicKeyError";
  }
}
export function trustedPluginPublicKeys(input: string | undefined): Buffer[] {
  if (!input?.trim()) return [];
  const result = new Map<string, Buffer>();
  for (const token of input
    .split(/[\s,;]+/)
    .map((value) => value.trim())
    .filter(Boolean)) {
    if (token.length > 64) {
      throw new PluginPublicKeyError(
        "WSD_PLUGIN_PUBKEY enthält einen überlangen Schlüssel",
      );
    }
    let bytes: Buffer;
    if (/^[0-9a-fA-F]{64}$/.test(token)) {
      bytes = Buffer.from(token, "hex");
    } else {
      bytes = Buffer.from(token, "base64");
      if (bytes.toString("base64") !== token) {
        throw new PluginPublicKeyError(
          "WSD_PLUGIN_PUBKEY enthält keinen kanonischen Base64-Schlüssel",
        );
      }
    }
    if (bytes.length !== 32) {
      throw new PluginPublicKeyError(
        "WSD_PLUGIN_PUBKEY erwartet 32 Byte lange Ed25519-Schlüssel",
      );
    }
    result.set(bytes.toString("base64"), bytes);
  }
  return [...result.values()];
}
