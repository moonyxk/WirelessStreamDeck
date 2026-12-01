import { describe, expect, it } from "vitest";

import {
  compareSemVer,
  getPluginCatalog,
  validatePluginIndex,
} from "../lib/plugins";
import { pluginFixture, releaseAssets } from "./plugin-fixture";

describe("plugin catalog", () => {
  it("treats the empty official index as valid data without inventing PowerPoint", async () => {
    const request = mockGitHub([], []);
    const catalog = await getPluginCatalog({ fetch: request });
    expect(catalog.plugins).toEqual([]);
    expect(catalog.warnings).toEqual([]);
  });

  it("builds latest entries and release history from validated GitHub metadata", async () => {
    const fixture = pluginFixture();
    const release = {
      id: 42,
      draft: false,
      prerelease: false,
      tag_name: "sample-v1.2.3",
      name: "Sample Plugin v1.2.3",
      body: JSON.stringify(fixture.entry),
      published_at: "2026-12-01T12:00:00Z",
      html_url:
        "https://github.com/moonyxk/wsd-plugins/releases/tag/sample-v1.2.3",
      assets: releaseAssets(fixture.entry),
    };
    const catalog = await getPluginCatalog({
      fetch: mockGitHub([fixture.entry], [release]),
      env: { WSD_PLUGIN_PUBKEY: fixture.publicKey.toString("base64") },
    });
    expect(catalog.plugins).toEqual([fixture.entry]);
    expect(catalog.history.sample?.[0]).toMatchObject({
      tag: "sample-v1.2.3",
      notes: "Test plugin.",
    });
    expect(catalog.signature_trust.sample).toBe("official");
  });

  it("rejects untrusted index URLs and duplicate versions", () => {
    const { entry } = pluginFixture();
    expect(() =>
      validatePluginIndex([
        { ...entry, download_url: "https://example.com/plugin.wsd" },
      ]),
    ).toThrow(/Download-URL/);
    expect(() => validatePluginIndex([entry, entry])).toThrow(/mehrfach/);
  });

  it("uses SemVer precedence including prereleases", () => {
    expect(compareSemVer("1.0.0", "1.0.0-rc.1")).toBeGreaterThan(0);
    expect(compareSemVer("1.0.0-rc.10", "1.0.0-rc.2")).toBeGreaterThan(0);
    expect(compareSemVer("2.0.0", "10.0.0")).toBeLessThan(0);
  });
});

function mockGitHub(entries: unknown[], releases: unknown[]): typeof fetch {
  return (async (input: URL | RequestInfo) => {
    const url = String(input);
    if (url.includes("/contents/index.json")) {
      return Response.json(entries);
    }
    if (url.includes("/releases")) {
      return Response.json(releases);
    }
    return new Response("missing", { status: 404 });
  }) as typeof fetch;
}
