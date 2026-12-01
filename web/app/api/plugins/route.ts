import { Buffer } from "node:buffer";

import { adminSession } from "../../../lib/auth";
import {
  PluginPackageError,
  parseTrustedPublicKeys,
  pluginEntryFromPackage,
  requireOfficialPluginPackage,
} from "../../../lib/plugin-package";
import {
  PluginPublishError,
  publishPluginRelease,
} from "../../../lib/plugin-publisher";
import {
  PluginUploadError,
  parsePluginUpload,
} from "../../../lib/plugin-upload";
import {
  PLUGIN_INDEX_REVALIDATE_SECONDS,
  PluginCatalogError,
  getPluginCatalog,
  pluginRepository,
  validatePluginEntry,
} from "../../../lib/plugins";

export const runtime = "nodejs";
export const dynamic = "force-dynamic";

export async function GET(): Promise<Response> {
  try {
    const catalog = await getPluginCatalog();
    if (catalog.plugins.length === 0 && catalog.warnings.length > 0) {
      return jsonError(
        "Plugin-Metadaten konnten nicht vollständig und sicher geladen werden",
        503,
        { "Cache-Control": "no-store" },
      );
    }
    const headers: Record<string, string> = {
      "Cache-Control": `public, max-age=0, s-maxage=${PLUGIN_INDEX_REVALIDATE_SECONDS}, stale-while-revalidate=${PLUGIN_INDEX_REVALIDATE_SECONDS}`,
      "X-Content-Type-Options": "nosniff",
      "X-WSD-Signature-Trust":
        Object.values(catalog.signature_trust).includes("unknown")
          ? "unknown"
          : "official",
    };
    if (catalog.warnings.length > 0) {
      headers["X-WSD-Plugin-Warnings"] = String(catalog.warnings.length);
    }
    return Response.json(catalog.plugins, { headers });
  } catch (error) {
    const message =
      error instanceof PluginCatalogError
        ? error.message
        : "Plugin-Galerie ist vorübergehend nicht verfügbar";
    return jsonError(message, 503, { "Cache-Control": "no-store" });
  }
}

export async function POST(request: Request): Promise<Response> {
  if (!adminSession(request)) {
    return jsonError("Admin-Anmeldung erforderlich", 401, {
      "Cache-Control": "no-store",
    });
  }
  if (!sameOrigin(request)) {
    return jsonError("Cross-Site-Upload ist nicht erlaubt", 403, {
      "Cache-Control": "no-store",
    });
  }
  let trustedKeys: Buffer[];
  let repository: string;
  try {
    trustedKeys = parseTrustedPublicKeys(process.env.WSD_PLUGIN_PUBKEY);
    repository = pluginRepository();
  } catch (error) {
    const message =
      error instanceof Error ? error.message : "Plugin-Veröffentlichung ist nicht konfiguriert";
    return jsonError(message, 503, { "Cache-Control": "no-store" });
  }
  if (trustedKeys.length === 0) {
    return jsonError(
      "Offizielle Veröffentlichung ist gesperrt: WSD_PLUGIN_PUBKEY ist nicht konfiguriert",
      503,
      { "Cache-Control": "no-store" },
    );
  }
  try {
    const upload = await parsePluginUpload(request);
    const verified = requireOfficialPluginPackage(upload.packageBytes, trustedKeys, {
      maximumBytes: 4 * 1024 * 1024,
    });
    const expectedFilename = `${verified.id}-${verified.version}.wsd`;
    if (upload.filename !== expectedFilename) {
      throw new PluginPackageError(
        `Dateiname muss exakt ${expectedFilename} lauten`,
      );
    }
    const entry = pluginEntryFromPackage(
      upload.packageBytes,
      verified,
      repository,
      upload.description,
    );
    validatePluginEntry(entry, repository);
    const release = await publishPluginRelease({
      entry,
      packageBytes: upload.packageBytes,
      icon: verified.icon,
    });
    return Response.json(
      { ok: true, plugin: entry, release_url: release.html_url },
      {
        status: 201,
        headers: {
          "Cache-Control": "no-store",
          "X-Content-Type-Options": "nosniff",
        },
      },
    );
  } catch (error) {
    return uploadError(error);
  }
}

function uploadError(error: unknown): Response {
  if (
    error instanceof PluginUploadError ||
    error instanceof PluginPublishError
  ) {
    return jsonError(error.message, error.status, { "Cache-Control": "no-store" });
  }
  if (error instanceof PluginPackageError || error instanceof PluginCatalogError) {
    return jsonError(error.message, 400, {
      "Cache-Control": "no-store",
    });
  }
  return jsonError("Plugin-Upload ist fehlgeschlagen", 502, {
    "Cache-Control": "no-store",
  });
}

function jsonError(
  error: string,
  status: number,
  headers: Record<string, string> = {},
): Response {
  return Response.json(
    { error },
    {
      status,
      headers: {
        "X-Content-Type-Options": "nosniff",
        ...headers,
      },
    },
  );
}

function sameOrigin(request: Request): boolean {
  const origin = request.headers.get("origin");
  if (!origin) return true;
  try {
    return new URL(origin).origin === new URL(request.url).origin;
  } catch {
    return false;
  }
}
