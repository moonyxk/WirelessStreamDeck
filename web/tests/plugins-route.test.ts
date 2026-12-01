import { Buffer } from "node:buffer";
import { createHash } from "node:crypto";
import { afterEach, describe, expect, it, vi } from "vitest";

import {
  SESSION_COOKIE,
  SESSION_SECONDS,
  createSession,
} from "../lib/auth";
import { POST } from "../app/api/plugins/route";
import { pluginFixture } from "./plugin-fixture";

const ADMIN = {
  username: "owner",
  password: "correct horse",
  sessionSecret: "01234567890123456789012345678901",
};

afterEach(() => {
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
});

describe("POST /api/plugins", () => {
  it("returns 401 without an admin session", async () => {
    const response = await POST(uploadRequest(Buffer.from("not-a-package")));
    expect(response.status).toBe(401);
    expect(await response.json()).toEqual({ error: "Admin-Anmeldung erforderlich" });
  });

  it("publishes a verified official package through a draft GitHub release", async () => {
    const fixture = pluginFixture();
    configureUpload(fixture.publicKey);
    const fetchMock = mockGitHubPublish();
    vi.stubGlobal("fetch", fetchMock);

    const response = await POST(uploadRequest(fixture.package, true));

    expect(response.status).toBe(201);
    const body = await response.json();
    expect(body.plugin).toMatchObject({ id: "sample", version: "1.2.3" });
    expect(fetchMock).toHaveBeenCalledWith(
      expect.stringContaining("/releases/77"),
      expect.objectContaining({ method: "PATCH" }),
    );
  });

  it("rejects malformed signatures and hashes", async () => {
    const signature = pluginFixture({ corruptSignature: true });
    configureUpload(signature.publicKey);
    const invalidSignature = await POST(uploadRequest(signature.package, true));
    expect(invalidSignature.status).toBe(400);

    const hash = pluginFixture({ wrongHash: true });
    configureUpload(hash.publicKey);
    const invalidHash = await POST(uploadRequest(hash.package, true));
    expect(invalidHash.status).toBe(400);
  });

  it("rejects a request package larger than 4 MiB", async () => {
    const fixture = pluginFixture();
    configureUpload(fixture.publicKey);
    const oversized = Buffer.alloc(4 * 1024 * 1024 + 1);
    const response = await POST(uploadRequest(oversized, true));
    expect(response.status).toBe(413);
  });

  it("blocks automated upload when official public keys are not configured", async () => {
    vi.stubEnv("ADMIN_USERNAME", ADMIN.username);
    vi.stubEnv("ADMIN_PASSWORD", ADMIN.password);
    vi.stubEnv("ADMIN_SESSION_SECRET", ADMIN.sessionSecret);
    vi.stubEnv("WSD_PLUGIN_PUBKEY", "");
    vi.stubEnv("GITHUB_PLUGINS_TOKEN", "test-write-token");
    const response = await POST(uploadRequest(pluginFixture().package, true));
    expect(response.status).toBe(503);
    expect(await response.json()).toEqual({
      error:
        "Offizielle Veröffentlichung ist gesperrt: WSD_PLUGIN_PUBKEY ist nicht konfiguriert",
    });
  });

  it("deletes a draft when an asset upload fails before publication", async () => {
    const fixture = pluginFixture();
    configureUpload(fixture.publicKey);
    const fetchMock = mockGitHubPublish(true);
    vi.stubGlobal("fetch", fetchMock);
    const response = await POST(uploadRequest(fixture.package, true));
    expect(response.status).toBe(502);
    expect(fetchMock).toHaveBeenCalledWith(
      expect.stringContaining("/releases/77"),
      expect.objectContaining({ method: "DELETE" }),
    );
  });
});

function configureUpload(publicKey: Buffer): void {
  vi.stubEnv("ADMIN_USERNAME", ADMIN.username);
  vi.stubEnv("ADMIN_PASSWORD", ADMIN.password);
  vi.stubEnv("ADMIN_SESSION_SECRET", ADMIN.sessionSecret);
  vi.stubEnv("WSD_PLUGIN_PUBKEY", publicKey.toString("base64"));
  vi.stubEnv("GITHUB_PLUGINS_TOKEN", "test-write-token");
  vi.stubEnv("GITHUB_PLUGINS_REPO", "moonyxk/wsd-plugins");
}

function uploadRequest(packageBytes: Buffer, authorized = false): Request {
  const form = new FormData();
  form.set("description", "Automated test release.");
  form.set("package", new Blob([new Uint8Array(packageBytes)]), "sample-1.2.3.wsd");
  const headers = new Headers();
  if (authorized) {
    const session = createSession(ADMIN, "owner", new Date());
    headers.set("Cookie", `${SESSION_COOKIE}=${session}`);
    expect(SESSION_SECONDS).toBe(12 * 60 * 60);
  }
  return new Request("https://wsd.test/api/plugins", {
    method: "POST",
    headers,
    body: form,
  });
}

function mockGitHubPublish(failUpload = false): ReturnType<typeof vi.fn> {
  return vi.fn(async (input: URL | RequestInfo, init?: RequestInit) => {
    const url = new URL(String(input));
    const method = init?.method ?? "GET";
    if (url.pathname.endsWith("/git/ref/tags/sample-v1.2.3")) {
      return new Response("missing", { status: 404 });
    }
    if (method === "POST" && url.pathname.endsWith("/releases")) {
      return Response.json({
        id: 77,
        html_url:
          "https://github.com/moonyxk/wsd-plugins/releases/tag/sample-v1.2.3",
        upload_url:
          "https://uploads.github.com/repos/moonyxk/wsd-plugins/releases/77/assets{?name,label}",
        draft: true,
        tag_name: "sample-v1.2.3",
      });
    }
    if (method === "POST" && url.hostname === "uploads.github.com") {
      if (failUpload) return new Response("upload failed", { status: 500 });
      const bytes = Buffer.from(init?.body as Uint8Array);
      return Response.json({
        name: url.searchParams.get("name"),
        state: "uploaded",
        size: bytes.length,
        digest: `sha256:${createHash("sha256").update(bytes).digest("hex")}`,
      });
    }
    if (method === "DELETE" && url.pathname.endsWith("/releases/77")) {
      return new Response(null, { status: 204 });
    }
    if (method === "PATCH" && url.pathname.endsWith("/releases/77")) {
      return Response.json({
        id: 77,
        html_url:
          "https://github.com/moonyxk/wsd-plugins/releases/tag/sample-v1.2.3",
        upload_url:
          "https://uploads.github.com/repos/moonyxk/wsd-plugins/releases/77/assets{?name,label}",
        draft: false,
        tag_name: "sample-v1.2.3",
      });
    }
    return new Response("unexpected", { status: 500 });
  });
}
