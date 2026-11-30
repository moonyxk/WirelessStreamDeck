import { webcrypto } from "node:crypto";
import { describe, expect, test } from "vitest";

import {
  DEBUG_TOKEN_CONTEXT,
  SESSION_COOKIE,
  adminSession,
  authLogin,
  authLogout,
  createSession,
  debugPublicKey,
  parseDebugCallback,
  verifySession,
  type AdminConfig,
} from "../lib/auth";
import type { Backend } from "../lib/backend";

const config: AdminConfig = {
  username: "root",
  password: "correct horse battery staple",
  sessionSecret: "s".repeat(40),
  signingKey: Buffer.alloc(32, 7).toString("base64"),
};
const now = new Date("2026-01-01T12:00:00Z");
const state = "A".repeat(32);
const callback = "http://127.0.0.1:43123/callback";

function backend(allowed = true): Backend & { keys: string[] } {
  const keys: string[] = [];
  return {
    keys,
    async consumeRateLimit(key: string) {
      keys.push(key);
      return allowed;
    },
  } as unknown as Backend & { keys: string[] };
}

function login(fields: Record<string, string>, rate = backend()) {
  const request = new Request("https://wsd.example/api/auth/login", {
    method: "POST",
    headers: {
      "content-type": "application/x-www-form-urlencoded",
      "x-forwarded-for": "203.0.113.9",
    },
    body: new URLSearchParams(fields).toString(),
  });
  return authLogin(request, { backend: rate, config, now: () => now });
}

async function verifyToken(token: string): Promise<Record<string, unknown>> {
  const [payload, signature] = token.split(".");
  const key = await webcrypto.subtle.importKey(
    "raw",
    Buffer.from(debugPublicKey(config.signingKey!), "base64"),
    { name: "Ed25519" },
    false,
    ["verify"],
  );
  const valid = await webcrypto.subtle.verify(
    { name: "Ed25519" },
    key,
    Buffer.from(signature, "base64url"),
    Buffer.from(`${DEBUG_TOKEN_CONTEXT}${payload}`),
  );
  expect(valid).toBe(true);
  return JSON.parse(Buffer.from(payload, "base64url").toString("utf8"));
}

describe("admin login", () => {
  test("rejects a wrong password without a session", async () => {
    const response = await login({ username: "root", password: "nope" });
    expect(response.status).toBe(303);
    expect(response.headers.get("location")).toBe("https://wsd.example/auth?error=invalid");
    expect(response.headers.get("set-cookie")).toBeNull();
  });

  test("rate limits by hashed client address", async () => {
    const rate = backend(false);
    const response = await login({ username: "root", password: config.password }, rate);
    expect(response.headers.get("location")).toContain("error=rate_limited");
    expect(response.headers.get("set-cookie")).toBeNull();
    expect(rate.keys[0]).toMatch(/^wsd:admin-login:/);
    expect(rate.keys[0]).not.toContain("203.0.113.9");
  });

  test("sets a strict session cookie for a browser login", async () => {
    const response = await login({ username: "root", password: config.password });
    expect(response.headers.get("location")).toBe("https://wsd.example/auth");
    const cookie = response.headers.get("set-cookie") ?? "";
    expect(cookie).toContain(`${SESSION_COOKIE}=`);
    expect(cookie).toContain("HttpOnly");
    expect(cookie).toContain("Secure");
    expect(cookie).toContain("SameSite=Strict");
    const value = cookie.split(";")[0].split("=")[1];
    const request = new Request("https://wsd.example/", {
      headers: { cookie: `other=1; ${SESSION_COOKIE}=${value}` },
    });
    expect(adminSession(request, { config, now: () => now })?.sub).toBe("root");
  });

  test("redirects a debug login to the loopback with a signed token", async () => {
    const response = await login({
      username: "root",
      password: config.password,
      callback,
      state,
    });
    const location = new URL(response.headers.get("location") ?? "");
    expect(location.origin).toBe("http://127.0.0.1:43123");
    expect(location.pathname).toBe("/callback");
    expect(location.searchParams.get("state")).toBe(state);
    const claims = await verifyToken(location.searchParams.get("token") ?? "");
    expect(claims).toMatchObject({ v: 1, scope: "wsd-debug", sub: "root", state });
    expect(Number(claims.exp) - Number(claims.iat)).toBe(300);
    expect(claims.iat).toBe(now.getTime() / 1000);
  });

  test("never redirects to a foreign callback", async () => {
    for (const target of [
      "https://evil.example/callback",
      "http://localhost:43123/callback",
      "http://127.0.0.1:80/callback",
      "http://127.0.0.1:43123/other",
      "http://127.0.0.1:43123/callback?x=1",
      "http://user@127.0.0.1:43123/callback",
    ]) {
      expect(parseDebugCallback(target, state)).toBeNull();
      const response = await login({
        username: "root",
        password: config.password,
        callback: target,
        state,
      });
      expect(new URL(response.headers.get("location") ?? "").origin).toBe("https://wsd.example");
      expect(response.headers.get("location")).toContain("error=callback");
      expect(response.headers.get("set-cookie")).toBeNull();
    }
    expect(parseDebugCallback(callback, "short")).toBeNull();
    expect(parseDebugCallback(callback, state)?.url.toString()).toBe(callback);
  });

  test("rejects tampered or expired sessions", () => {
    const value = createSession(config, "root", now);
    expect(verifySession(config, value, now)?.sub).toBe("root");
    const [payload, mac] = value.split(".");
    const forged = Buffer.from(JSON.stringify({ sub: "root", exp: 9_999_999_999 })).toString(
      "base64url",
    );
    expect(verifySession(config, `${forged}.${mac}`, now)).toBeNull();
    expect(verifySession(config, `${payload}.${mac.slice(1)}x`, now)).toBeNull();
    expect(verifySession({ ...config, sessionSecret: "t".repeat(40) }, value, now)).toBeNull();
    expect(verifySession(config, value, new Date(now.getTime() + 13 * 3600 * 1000))).toBeNull();
  });

  test("logout clears the cookie", () => {
    const response = authLogout(new Request("https://wsd.example/api/auth/logout"));
    expect(response.status).toBe(303);
    expect(response.headers.get("set-cookie")).toContain("Max-Age=0");
  });
});
