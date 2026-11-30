import type { Backend } from "./backend";
import { BackendError, defaultBackend } from "./backend";
import {
  ValidationError,
  configSignatureMessage,
  deletePairSignatureMessage,
  hashRateKey,
  pairSignatureMessage,
  parseCodeHash,
  parseConfigInput,
  parsePairCreateInput,
  parsePairDeleteInput,
  parseRoomInput,
  readJson,
  verifyHostSignature,
} from "./protocol";

interface ApiOptions {
  backend?: Backend;
  now?: () => Date;
}

export async function roomsPost(
  request: Request,
  options: ApiOptions = {},
): Promise<Response> {
  return handle(request, async () => {
    const backend = options.backend ?? defaultBackend();
    await requireRateLimit(backend, request, "rooms-create", 60, 10);
    const input = parseRoomInput(await readJson(request));
    const id = await backend.createRoom(input);
    return json({ room_id: id }, 201);
  });
}

export async function pairGet(
  request: Request,
  options: ApiOptions = {},
): Promise<Response> {
  return handle(request, async () => {
    const backend = options.backend ?? defaultBackend();
    await requireRateLimit(backend, request, "pair-resolve", 60, 5);
    const codeHash = parseCodeHash(new URL(request.url).searchParams.get("code_hash"));
    const pair = await backend.consumePair(codeHash);
    if (!pair) {
      return json({ error: "Pairing code not found" }, 404);
    }
    return json(pair);
  });
}

export async function pairPost(
  request: Request,
  options: ApiOptions = {},
): Promise<Response> {
  return handle(request, async () => {
    const backend = options.backend ?? defaultBackend();
    await requireRateLimit(backend, request, "pair-create", 60, 10);
    const input = parsePairCreateInput(await readJson(request));
    const room = await backend.getRoom(input.room_id);
    if (!room) {
      return json({ error: "Room not found" }, 404);
    }
    if (!(await verifyHostSignature(room.host_pubkey, input.signature, pairSignatureMessage(input)))) {
      return json({ error: "Invalid host signature" }, 403);
    }
    const expiresAt = new Date(
      (options.now?.() ?? new Date()).getTime() + input.ttl_seconds * 1000,
    ).toISOString();
    await backend.createPair(
      {
        room_id: input.room_id,
        salt_code: input.salt_code,
        payload: input.payload,
        expires_at: expiresAt,
      },
      input.code_hash,
    );
    return json({ code_hash: input.code_hash, expires_at: expiresAt }, 201);
  });
}

export async function pairDelete(
  request: Request,
  options: ApiOptions = {},
): Promise<Response> {
  return handle(request, async () => {
    const backend = options.backend ?? defaultBackend();
    await requireRateLimit(backend, request, "pair-delete", 60, 10);
    const input = parsePairDeleteInput(await readJson(request));
    const room = await backend.getRoom(input.room_id);
    if (!room) {
      return json({ error: "Room not found" }, 404);
    }
    if (
      !(await verifyHostSignature(
        room.host_pubkey,
        input.signature,
        deletePairSignatureMessage(input),
      ))
    ) {
      return json({ error: "Invalid host signature" }, 403);
    }
    await backend.revokePair(input.room_id, input.code_hash);
    return new Response(null, { status: 204 });
  });
}

export async function configPut(
  request: Request,
  options: ApiOptions = {},
): Promise<Response> {
  return handle(request, async () => {
    const backend = options.backend ?? defaultBackend();
    await requireRateLimit(backend, request, "config-write", 60, 10);
    const input = parseConfigInput(await readJson(request, 1_500_000));
    const room = await backend.getRoom(input.room_id);
    if (!room) {
      return json({ error: "Room not found" }, 404);
    }
    if (
      !(await verifyHostSignature(
        room.host_pubkey,
        input.signature,
        configSignatureMessage(input),
      ))
    ) {
      return json({ error: "Invalid host signature" }, 403);
    }
    const stored = await backend.storeConfig(input);
    if (!stored) {
      return json({ error: "Revision did not advance" }, 409);
    }
    return json({ revision: input.revision }, 200);
  });
}

export function health(): Response {
  return json({ ok: true, service: "wireless-stream-deck" });
}

async function requireRateLimit(
  backend: Backend,
  request: Request,
  route: string,
  windowSeconds: number,
  maximum: number,
): Promise<void> {
  const client = clientIp(request);
  const allowed = await backend.consumeRateLimit(
    `wsd:${route}:${hashRateKey(client)}`,
    windowSeconds,
    maximum,
  );
  if (!allowed) {
    throw new ApiError(429, "rate_limited", {
      "Retry-After": String(windowSeconds),
    });
  }
}

export function clientIp(request: Request): string {
  const forwarded = request.headers.get("x-forwarded-for");
  return forwarded?.split(",")[0]?.trim() || request.headers.get("x-real-ip") || "unknown";
}

async function handle(
  _request: Request,
  run: () => Promise<Response>,
): Promise<Response> {
  try {
    return await run();
  } catch (error) {
    if (error instanceof ValidationError) {
      return json({ error: error.message }, 400);
    }
    if (error instanceof BackendError) {
      console.error("Wireless Stream Deck backend failed", error.message);
      return json(
        { error: error.status === 503 ? error.message : "Backend unavailable" },
        error.status,
      );
    }
    if (error instanceof ApiError) {
      return new Response(JSON.stringify({ error: error.code }), {
        status: error.status,
        headers: {
          "Content-Type": "application/json",
          ...error.headers,
        },
      });
    }
    console.error("Wireless Stream Deck API request failed", error);
    return json({ error: "Internal server error" }, 500);
  }
}

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: {
      "Content-Type": "application/json",
      "Cache-Control": "no-store",
    },
  });
}

class ApiError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    readonly headers: Record<string, string> = {},
  ) {
    super(code);
  }
}
