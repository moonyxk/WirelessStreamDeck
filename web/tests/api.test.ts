import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

import { configPut, health, pairDelete, pairGet, pairPost, roomsPost } from "../lib/api";
import { SupabaseBackend, type Backend, type PairRecord, type StoredRoom } from "../lib/backend";
import {
  configSignatureMessage,
  deletePairSignatureMessage,
  pairSignatureMessage,
  type CreatePairInput,
  type DeletePairInput,
  type StoreConfigInput,
} from "../lib/protocol";

class MemoryBackend implements Backend {
  allowed = true;
  rooms = new Map<string, StoredRoom>();
  pairs = new Map<string, PairRecord>();
  revisions = new Map<string, number>();
  lastRateKey = "";

  async consumeRateLimit(key: string): Promise<boolean> {
    this.lastRateKey = key;
    return this.allowed;
  }

  async createRoom(): Promise<string> {
    return "00000000-0000-4000-8000-000000000001";
  }

  async getRoom(roomId: string) {
    return this.rooms.get(roomId) ?? null;
  }

  async createPair(record: PairRecord, codeHash: string) {
    this.pairs.set(codeHash, record);
  }

  async consumePair(codeHash: string) {
    const pair = this.pairs.get(codeHash);
    this.pairs.delete(codeHash);
    return pair
      ? {
          salt_code: pair.salt_code,
          payload: pair.payload,
        }
      : null;
  }

  async revokePair(roomId: string, codeHash: string) {
    if (this.pairs.get(codeHash)?.room_id === roomId) {
      this.pairs.delete(codeHash);
    }
  }

  async storeConfig(input: {
    room_id: string;
    revision: number;
    nonce: string;
    ciphertext: string;
  }) {
    const previous = this.revisions.get(input.room_id) ?? -1;
    if (input.revision <= previous) {
      return false;
    }
    this.revisions.set(input.room_id, input.revision);
    return true;
  }
}

const roomId = "11111111-1111-4111-8111-111111111111";
const salt = base64(16, 1);
const verifier = base64(32, 2);
const nonce = base64(24, 3);
const ciphertext = base64(64, 4);
const pairPayload = base64(48, 5);
const pairSalt = base64(16, 6);
const codeHash = "ab".repeat(32);

let backend: MemoryBackend;
let privateKey: CryptoKey;
let publicKey: string;

beforeEach(async () => {
  backend = new MemoryBackend();
  const generated = (await crypto.subtle.generateKey(
    { name: "Ed25519" },
    true,
    ["sign", "verify"],
  )) as CryptoKeyPair;
  privateKey = generated.privateKey;
  publicKey = Buffer.from(await crypto.subtle.exportKey("raw", generated.publicKey)).toString(
    "base64",
  );
  backend.rooms.set(roomId, { id: roomId, host_pubkey: publicKey });
});

afterEach(() => {
  vi.unstubAllEnvs();
});

test("Supabase accepts the current secret-key environment name", async () => {
  vi.stubEnv("SUPABASE_URL", "https://example.supabase.co");
  vi.stubEnv("SUPABASE_SECRET_KEY", "sb_secret_current");
  vi.stubEnv("SUPABASE_SERVICE_ROLE_KEY", "legacy-key");
  let requestInit: RequestInit | undefined;
  const fetcher: typeof fetch = async (_input, init) => {
    requestInit = init;
    return new Response(JSON.stringify([{ id: roomId }]), {
      headers: { "Content-Type": "application/json" },
    });
  };

  const service = SupabaseBackend.fromEnvironment(fetcher);
  await service.createRoom({ salt, host_pubkey: publicKey, verifier });

  const headers = new Headers(requestInit?.headers);
  expect(headers.get("apikey")).toBe("sb_secret_current");
  expect(headers.get("Authorization")).toBe("Bearer sb_secret_current");
});

test("Supabase accepts empty successful minimal responses for pairing writes", async () => {
  const fetcher = vi.fn<typeof fetch>(async () => new Response(null, { status: 201 }));
  const service = new SupabaseBackend("https://example.supabase.co", "key", fetcher);

  await expect(service.createPair({
    room_id: roomId,
    salt_code: pairSalt,
    payload: pairPayload,
    expires_at: "2026-11-29T12:10:00.000Z",
  }, codeHash)).resolves.toBeUndefined();
  await expect(service.revokePair(roomId, codeHash)).resolves.toBeUndefined();
  expect(new Headers(fetcher.mock.calls[0][1]?.headers).get("Prefer")).toBe("return=minimal");
  expect(new Headers(fetcher.mock.calls[1][1]?.headers).get("Prefer")).toBe("return=minimal");
});

test.each([
  [200, ""],
  [200, "not json"],
  [204, null],
])("invalid Supabase JSON with status %i produces a controlled backend error", async (status, body) => {
  const service = new SupabaseBackend(
    "https://example.supabase.co",
    "key",
    async () => new Response(body, { status }),
  );
  const log = vi.spyOn(console, "error").mockImplementation(() => {});
  try {
    const response = await roomsPost(
      jsonRequest("http://localhost/api/rooms", { salt, host_pubkey: publicKey, verifier }),
      { backend: service },
    );
    expect(response.status).toBe(502);
    expect(await response.json()).toEqual({ error: "Backend unavailable" });
    expect(log).toHaveBeenCalledWith(
      "Wireless Stream Deck backend failed",
      `Supabase rpc/consume_rate_limit returned invalid JSON (${status})`,
    );
  } finally {
    log.mockRestore();
  }
});

describe("room API", () => {
  test("creates a strictly validated room", async () => {
    const response = await roomsPost(
      jsonRequest("http://localhost/api/rooms", {
        salt,
        host_pubkey: publicKey,
        verifier,
      }),
      { backend },
    );

    expect(response.status).toBe(201);
    expect(backend.lastRateKey).toMatch(/^wsd:rooms-create:/);
    expect(await response.json()).toEqual({
      room_id: "00000000-0000-4000-8000-000000000001",
    });
  });

  test("rejects malformed base64 and rate-limited requests", async () => {
    const malformed = await roomsPost(
      jsonRequest("http://localhost/api/rooms", {
        salt: "not base64",
        host_pubkey: publicKey,
        verifier,
      }),
      { backend },
    );
    expect(malformed.status).toBe(400);

    backend.allowed = false;
    const limited = await roomsPost(
      jsonRequest("http://localhost/api/rooms", {
        salt,
        host_pubkey: publicKey,
        verifier,
      }),
      { backend },
    );
    expect(limited.status).toBe(429);
    expect(limited.headers.get("Retry-After")).toBe("60");
  });
});

describe("pair API", () => {
  test("stores only a host-signed pairing payload", async () => {
    const input = pairInput();
    input.signature = await sign(pairSignatureMessage(input));
    const response = await pairPost(jsonRequest("http://localhost/api/pair", input), {
      backend,
      now: () => new Date("2026-11-29T12:00:00Z"),
    });

    expect(response.status).toBe(201);
    expect(backend.pairs.get(codeHash)?.expires_at).toBe("2026-11-29T12:10:00.000Z");
  });

  test("rejects a modified payload with 403", async () => {
    const input = pairInput();
    input.signature = await sign(pairSignatureMessage(input));
    input.payload = base64(48, 9);
    const response = await pairPost(jsonRequest("http://localhost/api/pair", input), {
      backend,
    });
    expect(response.status).toBe(403);
    expect(backend.pairs.has(codeHash)).toBe(false);
  });

  test("resolving is one-time and unknown codes have the same 404 shape", async () => {
    backend.pairs.set(codeHash, {
      room_id: roomId,
      salt_code: pairSalt,
      payload: pairPayload,
      expires_at: "2026-11-29T12:10:00.000Z",
    });
    const url = `http://localhost/api/pair?code_hash=${codeHash}`;
    const first = await pairGet(new Request(url), { backend });
    expect(first.status).toBe(200);
    expect(await first.json()).toEqual({ salt_code: pairSalt, payload: pairPayload });

    const second = await pairGet(new Request(url), { backend });
    expect(second.status).toBe(404);
    expect(await second.json()).toEqual({ error: "Pairing code not found" });
  });

  test("revocation requires the host signature", async () => {
    const input: DeletePairInput = {
      room_id: roomId,
      code_hash: codeHash,
      signature: "",
    };
    input.signature = await sign(deletePairSignatureMessage(input));
    const response = await pairDelete(jsonRequest("http://localhost/api/pair", input, "DELETE"), {
      backend,
    });
    expect(response.status).toBe(204);
  });
});

describe("config API", () => {
  test("accepts a monotonic signed snapshot and rejects a stale revision", async () => {
    backend.revisions.set(roomId, 4);
    const stale = configInput(4);
    stale.signature = await sign(configSignatureMessage(stale));
    const staleResponse = await configPut(
      jsonRequest("http://localhost/api/config", stale, "PUT"),
      { backend },
    );
    expect(staleResponse.status).toBe(409);

    const next = configInput(5);
    next.signature = await sign(configSignatureMessage(next));
    const response = await configPut(
      jsonRequest("http://localhost/api/config", next, "PUT"),
      { backend },
    );
    expect(response.status).toBe(200);
    expect(backend.revisions.get(roomId)).toBe(5);
  });
});

test("health is available without secrets", async () => {
  const response = health();
  expect(response.status).toBe(200);
  expect(await response.json()).toEqual({
    ok: true,
    service: "wireless-stream-deck",
  });
});

function jsonRequest(url: string, body: unknown, method = "POST"): Request {
  return new Request(url, {
    method,
    headers: {
      "Content-Type": "application/json",
      "X-Forwarded-For": "203.0.113.5",
    },
    body: JSON.stringify(body),
  });
}

function pairInput(): CreatePairInput {
  return {
    room_id: roomId,
    code_hash: codeHash,
    salt_code: pairSalt,
    payload: pairPayload,
    ttl_seconds: 600,
    signature: base64(64, 7),
  };
}

function configInput(revision: number): StoreConfigInput {
  return {
    room_id: roomId,
    revision,
    nonce,
    ciphertext,
    signature: base64(64, 8),
  };
}

async function sign(message: string): Promise<string> {
  const signature = await crypto.subtle.sign(
    "Ed25519",
    privateKey,
    new TextEncoder().encode(message),
  );
  return Buffer.from(signature).toString("base64");
}

function base64(length: number, fill: number): string {
  return Buffer.alloc(length, fill).toString("base64");
}
