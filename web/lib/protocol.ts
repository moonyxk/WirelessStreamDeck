import { createHash } from "node:crypto";

const UUID =
  /^[0-9a-f]{8}-[0-9a-f]{4}-[1-8][0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/i;
const CODE_HASH = /^[0-9a-f]{64}$/;
const BASE64 = /^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/;

export class ValidationError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "ValidationError";
  }
}

export interface CreateRoomInput {
  salt: string;
  host_pubkey: string;
  verifier: string;
}

export interface CreatePairInput {
  room_id: string;
  code_hash: string;
  salt_code: string;
  payload: string;
  ttl_seconds: number;
  signature: string;
}

export interface DeletePairInput {
  room_id: string;
  code_hash: string;
  signature: string;
}

export interface StoreConfigInput {
  room_id: string;
  revision: number;
  nonce: string;
  ciphertext: string;
  signature: string;
}

export function parseRoomInput(value: unknown): CreateRoomInput {
  const body = record(value);
  return {
    salt: base64(body.salt, "salt", 16, 16),
    host_pubkey: base64(body.host_pubkey, "host_pubkey", 32, 32),
    verifier: base64(body.verifier, "verifier", 32, 32),
  };
}

export function parsePairCreateInput(value: unknown): CreatePairInput {
  const body = record(value);
  const ttl = body.ttl_seconds === undefined ? 600 : body.ttl_seconds;
  if (typeof ttl !== "number" || !Number.isInteger(ttl) || ttl < 1 || ttl > 600) {
    throw new ValidationError("ttl_seconds must be an integer from 1 to 600");
  }
  return {
    room_id: uuid(body.room_id, "room_id"),
    code_hash: codeHash(body.code_hash),
    salt_code: base64(body.salt_code, "salt_code", 16, 16),
    payload: base64(body.payload, "payload", 1, 8192),
    ttl_seconds: ttl,
    signature: base64(body.signature, "signature", 64, 64),
  };
}

export function parsePairDeleteInput(value: unknown): DeletePairInput {
  const body = record(value);
  return {
    room_id: uuid(body.room_id, "room_id"),
    code_hash: codeHash(body.code_hash),
    signature: base64(body.signature, "signature", 64, 64),
  };
}

export function parseConfigInput(value: unknown): StoreConfigInput {
  const body = record(value);
  if (
    typeof body.revision !== "number" ||
    !Number.isSafeInteger(body.revision) ||
    body.revision < 0
  ) {
    throw new ValidationError("revision must be a non-negative safe integer");
  }
  return {
    room_id: uuid(body.room_id, "room_id"),
    revision: body.revision,
    nonce: base64(body.nonce, "nonce", 24, 24),
    ciphertext: base64(body.ciphertext, "ciphertext", 16, 1_048_576),
    signature: base64(body.signature, "signature", 64, 64),
  };
}

export function parseCodeHash(value: string | null): string {
  return codeHash(value);
}

export async function verifyHostSignature(
  publicKey: string,
  signature: string,
  message: string,
): Promise<boolean> {
  try {
    const key = await crypto.subtle.importKey(
      "raw",
      new Uint8Array(decodeBase64(publicKey, 32, 32)),
      { name: "Ed25519" },
      false,
      ["verify"],
    );
    return await crypto.subtle.verify(
      "Ed25519",
      key,
      new Uint8Array(decodeBase64(signature, 64, 64)),
      new TextEncoder().encode(message),
    );
  } catch {
    return false;
  }
}

export function pairSignatureMessage(input: CreatePairInput): string {
  return [
    "wsd-pair-v1",
    input.room_id,
    input.code_hash,
    input.salt_code,
    input.payload,
    String(input.ttl_seconds),
  ].join("\n");
}

export function deletePairSignatureMessage(input: DeletePairInput): string {
  return ["wsd-pair-delete-v1", input.room_id, input.code_hash].join("\n");
}

export function configSignatureMessage(input: StoreConfigInput): string {
  return `${input.room_id}|${input.revision}|${input.nonce}|${input.ciphertext}`;
}

export function hashRateKey(value: string): string {
  return createHash("sha256").update(value).digest("hex");
}

export function bytea(base64: string): string {
  return `\\x${Buffer.from(base64, "base64").toString("hex")}`;
}

export function byteaToBase64(value: unknown): string {
  if (typeof value !== "string" || !value.startsWith("\\x") || !/^[0-9a-f]+$/i.test(value.slice(2))) {
    throw new Error("Supabase returned an invalid bytea value");
  }
  return Buffer.from(value.slice(2), "hex").toString("base64");
}

export async function readJson(request: Request, maxBytes = 65_536): Promise<unknown> {
  const text = await request.text();
  if (Buffer.byteLength(text, "utf8") > maxBytes) {
    throw new ValidationError(`request body exceeds ${maxBytes} bytes`);
  }
  try {
    return JSON.parse(text);
  } catch {
    throw new ValidationError("request body is not valid JSON");
  }
}

function record(value: unknown): Record<string, unknown> {
  if (!value || typeof value !== "object" || Array.isArray(value)) {
    throw new ValidationError("request body must be a JSON object");
  }
  return value as Record<string, unknown>;
}

function uuid(value: unknown, field: string): string {
  if (typeof value !== "string" || !UUID.test(value)) {
    throw new ValidationError(`${field} must be a UUID`);
  }
  return value.toLowerCase();
}

function codeHash(value: unknown): string {
  if (typeof value !== "string" || !CODE_HASH.test(value)) {
    throw new ValidationError("code_hash must be a lowercase SHA-256 hex digest");
  }
  return value;
}

function base64(value: unknown, field: string, min: number, max: number): string {
  if (typeof value !== "string" || !value || !BASE64.test(value)) {
    throw new ValidationError(`${field} must be canonical base64`);
  }
  const bytes = Buffer.from(value, "base64");
  if (bytes.length < min || bytes.length > max || bytes.toString("base64") !== value) {
    throw new ValidationError(`${field} has an invalid length or encoding`);
  }
  return value;
}

function decodeBase64(value: string, min: number, max: number): Buffer {
  const canonical = base64(value, "base64", min, max);
  return Buffer.from(canonical, "base64");
}
