import { bytea, byteaToBase64 } from "./protocol";

export interface StoredRoom {
  id: string;
  host_pubkey: string;
}

export interface PairRecord {
  room_id: string;
  salt_code: string;
  payload: string;
  expires_at: string;
}

export interface Backend {
  consumeRateLimit(key: string, windowSeconds: number, maximum: number): Promise<boolean>;
  createRoom(input: {
    salt: string;
    host_pubkey: string;
    verifier: string;
  }): Promise<string>;
  getRoom(roomId: string): Promise<StoredRoom | null>;
  createPair(record: PairRecord, codeHash: string): Promise<void>;
  consumePair(codeHash: string): Promise<{ salt_code: string; payload: string } | null>;
  revokePair(roomId: string, codeHash: string): Promise<void>;
  storeConfig(input: {
    room_id: string;
    revision: number;
    nonce: string;
    ciphertext: string;
  }): Promise<boolean>;
}

export class BackendError extends Error {
  constructor(
    message: string,
    readonly status: number = 502,
    options?: ErrorOptions,
  ) {
    super(message, options);
    this.name = "BackendError";
  }
}

export class SupabaseBackend implements Backend {
  constructor(
    private readonly url: string,
    private readonly serverKey: string,
    private readonly fetcher: typeof fetch = fetch,
  ) {}

  static fromEnvironment(fetcher: typeof fetch = fetch): SupabaseBackend {
    const url = process.env.SUPABASE_URL;
    const key =
      process.env.SUPABASE_SECRET_KEY ?? process.env.SUPABASE_SERVICE_ROLE_KEY;
    if (!url || !key) {
      throw new BackendError("Supabase server environment is not configured", 503);
    }
    return new SupabaseBackend(url.replace(/\/+$/, ""), key, fetcher);
  }

  async consumeRateLimit(key: string, windowSeconds: number, maximum: number) {
    return this.rpc<boolean>("consume_rate_limit", {
      p_key: key,
      p_window_seconds: windowSeconds,
      p_maximum: maximum,
    });
  }

  async createRoom(input: {
    salt: string;
    host_pubkey: string;
    verifier: string;
  }): Promise<string> {
    const rows = await this.rest<Array<{ id: string }>>("rooms?select=id", {
      method: "POST",
      body: JSON.stringify({
        salt: bytea(input.salt),
        host_pubkey: input.host_pubkey,
        verifier: bytea(input.verifier),
      }),
      prefer: "return=representation",
    });
    if (!rows[0]?.id) {
      throw new BackendError("Supabase did not return a room id");
    }
    return rows[0].id;
  }

  async getRoom(roomId: string): Promise<StoredRoom | null> {
    const rows = await this.rpc<Array<{ id: string; host_pubkey: string }>>("get_room", {
      p_room_id: roomId,
    });
    return rows[0] ?? null;
  }

  async createPair(record: PairRecord, codeHash: string): Promise<void> {
    await this.rest("pair_codes", {
      method: "POST",
      body: JSON.stringify({
        room_id: record.room_id,
        code_hash: codeHash,
        salt_code: bytea(record.salt_code),
        payload: bytea(record.payload),
        expires_at: record.expires_at,
      }),
      prefer: "return=minimal",
    });
  }

  async consumePair(codeHash: string) {
    const rows = await this.rpc<Array<{ salt_code: unknown; payload: unknown }>>(
      "consume_pair_code",
      { p_code_hash: codeHash },
    );
    const row = rows[0];
    return row
      ? {
          salt_code: byteaToBase64(row.salt_code),
          payload: byteaToBase64(row.payload),
        }
      : null;
  }

  async revokePair(roomId: string, codeHash: string): Promise<void> {
    const query = new URLSearchParams({
      room_id: `eq.${roomId}`,
      code_hash: `eq.${codeHash}`,
    });
    await this.rest(`pair_codes?${query.toString()}`, {
      method: "DELETE",
      prefer: "return=minimal",
    });
  }

  async storeConfig(input: {
    room_id: string;
    revision: number;
    nonce: string;
    ciphertext: string;
  }): Promise<boolean> {
    return this.rpc<boolean>("store_room_config", {
      p_room_id: input.room_id,
      p_revision: input.revision,
      p_nonce_base64: input.nonce,
      p_ciphertext_base64: input.ciphertext,
    });
  }

  private async rpc<T>(name: string, body: unknown): Promise<T> {
    return this.rest<T>(`rpc/${name}`, {
      method: "POST",
      body: JSON.stringify(body),
    });
  }

  private async rest<T>(
    path: string,
    init: {
      method: "GET" | "POST" | "DELETE";
      body?: string;
      prefer?: string;
    },
  ): Promise<T> {
    const response = await this.fetcher(`${this.url}/rest/v1/${path}`, {
      method: init.method,
      headers: {
        apikey: this.serverKey,
        Authorization: `Bearer ${this.serverKey}`,
        "Content-Type": "application/json",
        ...(init.prefer ? { Prefer: init.prefer } : {}),
      },
      body: init.body,
      cache: "no-store",
    });
    if (!response.ok) {
      const detail = (await response.text()).slice(0, 400);
      throw new BackendError(`Supabase ${path} failed (${response.status}): ${detail}`, 502, {
        cause: new Error(detail),
      });
    }
    if (init.prefer === "return=minimal") {
      return undefined as T;
    }
    try {
      return (await response.json()) as T;
    } catch (error) {
      throw new BackendError(`Supabase ${path} returned invalid JSON (${response.status})`, 502, {
        cause: error,
      });
    }
  }
}

export function defaultBackend(): Backend {
  return SupabaseBackend.fromEnvironment();
}
