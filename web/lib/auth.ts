import {
  createHash,
  createHmac,
  createPrivateKey,
  createPublicKey,
  sign,
  timingSafeEqual,
  type KeyObject,
} from "node:crypto";

import { clientIp } from "./api";
import type { Backend } from "./backend";
import { BackendError, defaultBackend } from "./backend";
import { hashRateKey } from "./protocol";

export const SESSION_COOKIE = "wsd_admin";
export const SESSION_SECONDS = 12 * 60 * 60;
export const DEBUG_TOKEN_SECONDS = 5 * 60;
export const DEBUG_SCOPE = "wsd-debug";
/** Domain separator signed in front of every debug token payload. */
export const DEBUG_TOKEN_CONTEXT = "wsd-debug-v1.";

const SESSION_CONTEXT = "wsd-admin-session-v1.";
const STATE = /^[A-Za-z0-9_-]{22,128}$/;
const MAX_FORM_BYTES = 4096;
const LOGIN_WINDOW_SECONDS = 60;
const LOGIN_ATTEMPTS = 5;
const PKCS8_ED25519_PREFIX = Buffer.from("302e020100300506032b657004220420", "hex");

export interface AdminConfig {
  username: string;
  password: string;
  sessionSecret: string;
  /** Base64 Ed25519 seed (32 bytes); only the desktop debug login needs it. */
  signingKey?: string;
}

export interface AdminSession {
  sub: string;
  exp: number;
}

export interface DebugCallback {
  url: URL;
  state: string;
}

export interface AuthOptions {
  backend?: Backend;
  config?: AdminConfig;
  now?: () => Date;
}

export type AuthError = "invalid" | "rate_limited" | "callback" | "unavailable";

export function adminConfigFromEnvironment(
  env: Record<string, string | undefined> = process.env,
): AdminConfig {
  const username = env.ADMIN_USERNAME;
  const password = env.ADMIN_PASSWORD;
  const sessionSecret = env.ADMIN_SESSION_SECRET;
  if (!username || !password || !sessionSecret || sessionSecret.length < 32) {
    throw new BackendError("Admin login is not configured", 503);
  }
  return {
    username,
    password,
    sessionSecret,
    signingKey: env.ADMIN_SIGNING_KEY || undefined,
  };
}

/** Compares both fields in constant time and always checks both. */
export function credentialsMatch(
  config: AdminConfig,
  username: string,
  password: string,
): boolean {
  const user = digestEqual(username, config.username);
  const pass = digestEqual(password, config.password);
  return user && pass;
}

export function createSession(config: AdminConfig, sub: string, now: Date): string {
  const payload = encodeJson({ sub, exp: unixSeconds(now) + SESSION_SECONDS });
  return `${payload}.${sessionMac(config.sessionSecret, payload)}`;
}

export function verifySession(
  config: AdminConfig,
  value: string | null | undefined,
  now: Date,
): AdminSession | null {
  if (!value) {
    return null;
  }
  const parts = value.split(".");
  if (parts.length !== 2) {
    return null;
  }
  const [payload, mac] = parts;
  const expected = Buffer.from(sessionMac(config.sessionSecret, payload));
  const given = Buffer.from(mac);
  if (expected.length !== given.length || !timingSafeEqual(expected, given)) {
    return null;
  }
  const claims = decodeJson(payload);
  if (
    !claims ||
    typeof claims.sub !== "string" ||
    typeof claims.exp !== "number" ||
    claims.exp <= unixSeconds(now)
  ) {
    return null;
  }
  return { sub: claims.sub, exp: claims.exp };
}

export function sessionCookie(value: string): string {
  return `${SESSION_COOKIE}=${value}; Path=/; Max-Age=${SESSION_SECONDS}; HttpOnly; Secure; SameSite=Strict`;
}

export function clearedSessionCookie(): string {
  return `${SESSION_COOKIE}=; Path=/; Max-Age=0; HttpOnly; Secure; SameSite=Strict`;
}

export function readCookie(request: Request, name: string): string | null {
  const header = request.headers.get("cookie");
  if (!header) {
    return null;
  }
  for (const part of header.split(";")) {
    const index = part.indexOf("=");
    if (index > 0 && part.slice(0, index).trim() === name) {
      return part.slice(index + 1).trim();
    }
  }
  return null;
}

/**
 * The signed-in admin of a request, or `null`. Admin-only routes (such as the
 * planned plugin upload) call this before doing anything.
 */
export function adminSession(request: Request, options: AuthOptions = {}): AdminSession | null {
  try {
    const config = options.config ?? adminConfigFromEnvironment();
    return verifySession(
      config,
      readCookie(request, SESSION_COOKIE),
      options.now?.() ?? new Date(),
    );
  } catch {
    return null;
  }
}

/** Accepts only the desktop app's loopback listener as a redirect target. */
export function parseDebugCallback(callback: unknown, state: unknown): DebugCallback | null {
  if (typeof callback !== "string" || typeof state !== "string" || !STATE.test(state)) {
    return null;
  }
  let url: URL;
  try {
    url = new URL(callback);
  } catch {
    return null;
  }
  const port = Number(url.port);
  if (
    url.protocol !== "http:" ||
    url.hostname !== "127.0.0.1" ||
    url.username ||
    url.password ||
    url.search ||
    url.hash ||
    url.pathname !== "/callback" ||
    !Number.isInteger(port) ||
    port < 1024 ||
    port > 65535
  ) {
    return null;
  }
  return { url: new URL(`http://127.0.0.1:${port}/callback`), state };
}

/**
 * `<base64url(claims)>.<base64url(signature)>`, where the Ed25519 signature
 * covers `DEBUG_TOKEN_CONTEXT + base64url(claims)`.
 */
export function signDebugToken(
  signingKey: string,
  claims: { sub: string; state: string },
  now: Date,
): string {
  const iat = unixSeconds(now);
  const payload = encodeJson({
    v: 1,
    scope: DEBUG_SCOPE,
    sub: claims.sub,
    state: claims.state,
    iat,
    exp: iat + DEBUG_TOKEN_SECONDS,
  });
  const signature = sign(
    null,
    Buffer.from(`${DEBUG_TOKEN_CONTEXT}${payload}`, "utf8"),
    signingPrivateKey(signingKey),
  );
  return `${payload}.${signature.toString("base64url")}`;
}

/** The standard-base64 public key the desktop build embeds as `WSD_ADMIN_PUBKEY`. */
export function debugPublicKey(signingKey: string): string {
  const der = createPublicKey(signingPrivateKey(signingKey)).export({
    format: "der",
    type: "spki",
  });
  return der.subarray(der.length - 32).toString("base64");
}

export function authPath(input: {
  error?: AuthError;
  callback?: string | null;
  state?: string | null;
}): string {
  const query = new URLSearchParams();
  if (input.error) {
    query.set("error", input.error);
  }
  if (input.callback) {
    query.set("callback", input.callback);
  }
  if (input.state) {
    query.set("state", input.state);
  }
  const search = query.toString();
  return search ? `/auth?${search}` : "/auth";
}

export async function authLogin(request: Request, options: AuthOptions = {}): Promise<Response> {
  const form = await readForm(request);
  const rawCallback = form.get("callback");
  const rawState = form.get("state");
  const wantsDebug = Boolean(rawCallback || rawState);
  const back = (error: AuthError) =>
    redirect(request, authPath({ error, callback: rawCallback, state: rawState }));
  try {
    const config = options.config ?? adminConfigFromEnvironment();
    const callback = wantsDebug ? parseDebugCallback(rawCallback, rawState) : null;
    if (wantsDebug && !callback) {
      return back("callback");
    }
    if (callback && !config.signingKey) {
      return back("unavailable");
    }
    const backend = options.backend ?? defaultBackend();
    const allowed = await backend.consumeRateLimit(
      `wsd:admin-login:${hashRateKey(clientIp(request))}`,
      LOGIN_WINDOW_SECONDS,
      LOGIN_ATTEMPTS,
    );
    if (!allowed) {
      return back("rate_limited");
    }
    if (!credentialsMatch(config, form.get("username") ?? "", form.get("password") ?? "")) {
      console.warn("Wireless Stream Deck admin login rejected");
      return back("invalid");
    }
    const now = options.now?.() ?? new Date();
    const cookie = sessionCookie(createSession(config, config.username, now));
    if (callback && config.signingKey) {
      const target = new URL(callback.url);
      target.searchParams.set("state", callback.state);
      target.searchParams.set(
        "token",
        signDebugToken(config.signingKey, { sub: config.username, state: callback.state }, now),
      );
      return redirect(request, target.toString(), cookie);
    }
    return redirect(request, "/auth", cookie);
  } catch (error) {
    if (error instanceof BackendError) {
      console.error("Wireless Stream Deck admin login unavailable", error.message);
      return back("unavailable");
    }
    throw error;
  }
}

export function authLogout(request: Request): Response {
  return redirect(request, "/auth", clearedSessionCookie());
}

async function readForm(request: Request): Promise<URLSearchParams> {
  const type = request.headers.get("content-type") ?? "";
  if (!type.toLowerCase().startsWith("application/x-www-form-urlencoded")) {
    return new URLSearchParams();
  }
  const body = await request.text();
  if (Buffer.byteLength(body, "utf8") > MAX_FORM_BYTES) {
    return new URLSearchParams();
  }
  return new URLSearchParams(body);
}

function redirect(request: Request, location: string, cookie?: string): Response {
  const headers = new Headers({
    Location: new URL(location, request.url).toString(),
    "Cache-Control": "no-store",
    "Referrer-Policy": "no-referrer",
  });
  if (cookie) {
    headers.set("Set-Cookie", cookie);
  }
  return new Response(null, { status: 303, headers });
}

function signingPrivateKey(seedBase64: string): KeyObject {
  const seed = Buffer.from(seedBase64, "base64");
  if (seed.length !== 32) {
    throw new BackendError("ADMIN_SIGNING_KEY must be a base64 Ed25519 seed of 32 bytes", 503);
  }
  return createPrivateKey({
    key: Buffer.concat([PKCS8_ED25519_PREFIX, seed]),
    format: "der",
    type: "pkcs8",
  });
}

function digestEqual(left: string, right: string): boolean {
  return timingSafeEqual(sha256(left), sha256(right));
}

function sha256(value: string): Buffer {
  return createHash("sha256").update(value, "utf8").digest();
}

function sessionMac(secret: string, payload: string): string {
  return createHmac("sha256", secret).update(`${SESSION_CONTEXT}${payload}`).digest("base64url");
}

function encodeJson(value: unknown): string {
  return Buffer.from(JSON.stringify(value), "utf8").toString("base64url");
}

function decodeJson(value: string): Record<string, unknown> | null {
  try {
    const parsed: unknown = JSON.parse(Buffer.from(value, "base64url").toString("utf8"));
    return parsed && typeof parsed === "object" ? (parsed as Record<string, unknown>) : null;
  } catch {
    return null;
  }
}

function unixSeconds(now: Date): number {
  return Math.floor(now.getTime() / 1000);
}
