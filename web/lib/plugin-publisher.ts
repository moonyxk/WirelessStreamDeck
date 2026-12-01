import { Buffer } from "node:buffer";
import { createHash } from "node:crypto";

import type { PluginIndexEntry } from "./plugins";
import { pluginRepository } from "./plugins";

const API_ROOT = "https://api.github.com";

export interface PublishedPlugin {
  id: number;
  html_url: string;
  tag: string;
}

export class PluginPublishError extends Error {
  constructor(
    message: string,
    readonly status = 502,
  ) {
    super(message);
    this.name = "PluginPublishError";
  }
}

export async function publishPluginRelease(input: {
  entry: PluginIndexEntry;
  packageBytes: Uint8Array;
  icon: Uint8Array | null;
  env?: Record<string, string | undefined>;
  fetch?: typeof fetch;
}): Promise<PublishedPlugin> {
  const env = input.env ?? process.env;
  const token = env.GITHUB_PLUGINS_TOKEN?.trim();
  if (!token) {
    throw new PluginPublishError(
      "Plugin-Upload ist nicht eingerichtet: GITHUB_PLUGINS_TOKEN fehlt",
      503,
    );
  }
  const repository = pluginRepository(env);
  const request = input.fetch ?? fetch;
  const client = new GitHubPublisher(repository, token, request);
  const tag = `${input.entry.id}-v${input.entry.version}`;
  await client.rejectExistingTag(tag);
  let release: GitHubRelease | null = null;
  let publishStarted = false;
  try {
    release = await client.createDraft(tag, input.entry);
    const releaseAssets: Array<{
      name: string;
      bytes: Uint8Array;
      contentType: string;
    }> = [
      {
        name: `${input.entry.id}-${input.entry.version}.wsd`,
        bytes: input.packageBytes,
        contentType: "application/octet-stream",
      },
      {
        name: "index.json",
        bytes: Buffer.from(`${JSON.stringify([input.entry], null, 2)}\n`, "utf8"),
        contentType: "application/json",
      },
    ];
    if (input.icon) {
      releaseAssets.push({
        name: `${input.entry.id}-${input.entry.version}.png`,
        bytes: input.icon,
        contentType: "image/png",
      });
    }
    for (const asset of releaseAssets) {
      await client.upload(release, asset.name, asset.bytes, asset.contentType);
    }
    publishStarted = true;
    release = await client.publish(release);
    return {
      id: release.id,
      html_url: release.html_url,
      tag,
    };
  } catch (error) {
    if (release && !publishStarted) {
      let rolledBack = false;
      try {
        rolledBack = await client.deleteDraft(release.id);
      } catch {
        rolledBack = false;
      }
      if (!rolledBack) {
        throw new PluginPublishError(
          "Veröffentlichung fehlgeschlagen; der Draft-Release muss in GitHub manuell geprüft und gelöscht werden",
        );
      }
    }
    if (error instanceof PluginPublishError) throw error;
    throw new PluginPublishError(
      publishStarted
        ? "GitHub hat die Veröffentlichung begonnen. Der Release-Zustand muss manuell geprüft werden"
        : "GitHub-Veröffentlichung fehlgeschlagen",
    );
  }
}

interface GitHubRelease {
  id: number;
  html_url: string;
  upload_url: string;
  draft: boolean;
  tag_name: string;
}

class GitHubPublisher {
  private readonly base: string;

  constructor(
    private readonly repository: string,
    private readonly token: string,
    private readonly request: typeof fetch,
  ) {
    this.base = `/repos/${repository}`;
  }

  async rejectExistingTag(tag: string): Promise<void> {
    const response = await this.call(
      "GET",
      `${this.base}/git/ref/tags/${encodeURIComponent(tag)}`,
      undefined,
      true,
    );
    if (response.status === 404) return;
    if (response.ok) {
      throw new PluginPublishError("Tag oder Version existiert bereits", 409);
    }
    throw await githubError(response);
  }

  async createDraft(tag: string, entry: PluginIndexEntry): Promise<GitHubRelease> {
    const prerelease = tag.slice(tag.lastIndexOf("-v") + 2).includes("-");
    const response = await this.call("POST", `${this.base}/releases`, {
      tag_name: tag,
      target_commitish: "main",
      name: `${entry.name} v${entry.version}`,
      body: JSON.stringify(entry, null, 2),
      draft: true,
      prerelease,
      make_latest: "false",
    });
    if (response.status === 409 || response.status === 422) {
      throw new PluginPublishError("Tag oder Release existiert bereits", 409);
    }
    if (!response.ok) throw await githubError(response);
    const parsed = await readJson(response, "Release");
    const release = validateRelease(parsed);
    if (!release.draft || release.tag_name !== tag) {
      throw new PluginPublishError("GitHub hat einen unerwarteten Draft erzeugt");
    }
    return release;
  }

  async upload(
    release: GitHubRelease,
    name: string,
    bytes: Uint8Array,
    contentType: string,
  ): Promise<void> {
    const uploadUrl = validUploadUrl(release.upload_url, this.repository, release.id);
    uploadUrl.searchParams.set("name", name);
    const response = await this.callRaw("POST", uploadUrl, bytes, contentType);
    if (!response.ok) throw await githubError(response);
    const parsed = await readJson(response, "Asset");
    if (
      !isRecord(parsed) ||
      parsed.name !== name ||
      parsed.state !== "uploaded" ||
      parsed.size !== bytes.byteLength ||
      parsed.digest !== `sha256:${sha256(bytes)}`
    ) {
      throw new PluginPublishError(`GitHub bestätigte ${name} nicht vollständig`);
    }
  }

  async publish(release: GitHubRelease): Promise<GitHubRelease> {
    const response = await this.call("PATCH", `${this.base}/releases/${release.id}`, {
      draft: false,
      make_latest: "false",
    });
    if (!response.ok) throw await githubError(response);
    const published = validateRelease(await readJson(response, "Release"));
    if (published.draft || published.tag_name !== release.tag_name) {
      throw new PluginPublishError("GitHub hat den Plugin-Release nicht veröffentlicht");
    }
    return published;
  }

  async deleteDraft(id: number): Promise<boolean> {
    const response = await this.call("DELETE", `${this.base}/releases/${id}`, undefined, true);
    return response.status === 204 || response.status === 404;
  }

  private async call(
    method: string,
    path: string,
    body?: unknown,
    allowError = false,
  ): Promise<Response> {
    let response: Response;
    try {
      response = await this.request(`${API_ROOT}${path}`, {
        method,
        headers: this.headers(body === undefined ? undefined : "application/json"),
        body: body === undefined ? undefined : JSON.stringify(body),
        redirect: "error",
        cache: "no-store",
      });
    } catch {
      if (allowError) {
        throw new PluginPublishError("GitHub ist nicht erreichbar");
      }
      throw new PluginPublishError("GitHub ist nicht erreichbar");
    }
    return response;
  }

  private async callRaw(
    method: string,
    url: URL,
    body: Uint8Array,
    contentType: string,
  ): Promise<Response> {
    try {
      return await this.request(url, {
        method,
        headers: this.headers(contentType),
        body: Buffer.from(body),
        redirect: "error",
        cache: "no-store",
      });
    } catch {
      throw new PluginPublishError("GitHub ist beim Asset-Upload nicht erreichbar");
    }
  }

  private headers(contentType?: string): Record<string, string> {
    const headers: Record<string, string> = {
      Accept: "application/vnd.github+json",
      Authorization: `Bearer ${this.token}`,
      "User-Agent": "WirelessStreamDeck-Web",
      "X-GitHub-Api-Version": "2022-11-28",
    };
    if (contentType) headers["Content-Type"] = contentType;
    return headers;
  }
}

function validUploadUrl(value: string, repository: string, releaseId: number): URL {
  const url = new URL(value.replace(/\{\?name,label\}$/, ""));
  const expected = `/repos/${repository}/releases/${releaseId}/assets`;
  if (
    url.protocol !== "https:" ||
    url.hostname !== "uploads.github.com" ||
    url.username ||
    url.password ||
    url.pathname !== expected ||
    url.search ||
    url.hash
  ) {
    throw new PluginPublishError("GitHub lieferte eine ungültige Upload-URL");
  }
  return url;
}

function validateRelease(value: unknown): GitHubRelease {
  if (
    !isRecord(value) ||
    !Number.isSafeInteger(value.id) ||
    (value.id as number) <= 0 ||
    typeof value.html_url !== "string" ||
    typeof value.upload_url !== "string" ||
    typeof value.draft !== "boolean" ||
    typeof value.tag_name !== "string"
  ) {
    throw new PluginPublishError("GitHub lieferte eine ungültige Release-Antwort");
  }
  return value as unknown as GitHubRelease;
}

async function readJson(response: Response, label: string): Promise<unknown> {
  const text = await response.text();
  if (text.length > 128 * 1024) {
    throw new PluginPublishError(`${label}-Antwort von GitHub ist zu groß`);
  }
  try {
    return JSON.parse(text);
  } catch {
    throw new PluginPublishError(`${label}-Antwort von GitHub ist kein JSON`);
  }
}

async function githubError(response: Response): Promise<PluginPublishError> {
  if (response.status === 401 || response.status === 403) {
    return new PluginPublishError(
      "GITHUB_PLUGINS_TOKEN ist ungültig oder nicht berechtigt",
      503,
    );
  }
  if (response.status === 409 || response.status === 422) {
    return new PluginPublishError("GitHub konnte Version oder Tag nicht anlegen", 409);
  }
  await response.body?.cancel();
  return new PluginPublishError(`GitHub antwortete mit HTTP ${response.status}`);
}

function sha256(bytes: Uint8Array): string {
  return createHash("sha256").update(bytes).digest("hex");
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}
