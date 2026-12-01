import type { Metadata } from "next";
import Link from "next/link";
import { notFound } from "next/navigation";

import { capabilityLabels } from "@/lib/plugin-labels";
import {
  formatPluginBytes,
  getPluginById,
  getPluginCatalog,
} from "@/lib/plugins";

export const revalidate = 600;

type Params = { id: string };

export async function generateMetadata({
  params,
}: {
  params: Promise<Params>;
}): Promise<Metadata> {
  const { id } = await params;
  try {
    const result = getPluginById(await getPluginCatalog(), id);
    return result
      ? {
          title: `${result.plugin.name} · Plugins · Wireless Stream Deck`,
          description: result.plugin.description,
        }
      : { title: "Plugin nicht gefunden · Wireless Stream Deck" };
  } catch {
    return { title: "Plugin · Wireless Stream Deck" };
  }
}

export default async function PluginDetailPage({
  params,
}: {
  params: Promise<Params>;
}) {
  const { id } = await params;
  let result;
  let signatureTrust: "official" | "unknown" = "unknown";
  try {
    const catalog = await getPluginCatalog();
    result = getPluginById(catalog, id);
    signatureTrust = catalog.signature_trust[id] ?? "unknown";
  } catch {
    return (
      <main className="plugins-page">
        <Link className="plugin-back" href="/plugins">
          ← Zur Galerie
        </Link>
        <div className="plugin-notice plugin-notice-error" role="alert">
          Die verifizierten Release-Metadaten sind gerade nicht verfügbar.
        </div>
      </main>
    );
  }
  if (!result) notFound();
  const { plugin, history } = result;
  return (
    <main className="plugins-page plugin-detail">
      <Link className="plugin-back" href="/plugins">
        ← Zur Galerie
      </Link>
      <header className="plugin-detail-hero">
        <div className="plugin-icon plugin-icon-large" aria-hidden="true">
          {plugin.icon_url ? (
            // eslint-disable-next-line @next/next/no-img-element
            <img src={plugin.icon_url} alt="" width={96} height={96} />
          ) : (
            <span>{plugin.name.slice(0, 1).toUpperCase()}</span>
          )}
        </div>
        <div>
          <span className={`plugin-kicker signature-${signatureTrust}`}>
            {signatureTrust === "official"
              ? "Offizielles Plugin"
              : "Signaturstatus unbekannt"}
          </span>
          <h1>{plugin.name}</h1>
          <p className="plugin-detail-meta">
            <code>{plugin.id}</code> · v{plugin.version} ·{" "}
            {formatPluginBytes(plugin.size)}
          </p>
          <p>{plugin.description || "Offizielle Erweiterung für Wireless Stream Deck."}</p>
          {signatureTrust === "unknown" ? (
            <p className="plugin-notice">
              Der Server kennt keinen passenden öffentlichen Publisher-Key.
              Lade dieses Paket nur mit einer App, die die Signatur selbst
              gegen ihren eingebetteten offiziellen Key prüft.
            </p>
          ) : null}
          <div className="hero-actions plugin-detail-actions">
            <a className="button primary" href={plugin.download_url} download>
              Paket herunterladen
            </a>
          </div>
        </div>
      </header>

      <div className="plugin-detail-grid">
        <section className="plugin-detail-card">
          <span className="plugin-detail-label">Berechtigungen</span>
          <h2>Capabilities</h2>
          <ul className="plugin-capabilities">
            {capabilityLabels(plugin.capabilities).map((capability) => (
              <li key={capability}>{capability}</li>
            ))}
          </ul>
          <p>
            Die App zeigt dieselben Berechtigungen im Bestätigungsdialog. Die
            Galerie erteilt keine Rechte.
          </p>
        </section>
        <section className="plugin-detail-card">
          <span className="plugin-detail-label">Integritätsdaten</span>
          <h2>Eigenständig geprüft</h2>
          <dl className="plugin-checksums">
            <div>
              <dt>SHA-256</dt>
              <dd>
                <code>{plugin.sha256}</code>
              </dd>
            </div>
            <div>
              <dt>Publisher-Key</dt>
              <dd>
                <code>{plugin.signature_key}</code>
              </dd>
            </div>
          </dl>
        </section>
      </div>

      <section className="plugin-history">
        <div className="section-heading">
          <span>Versionen</span>
          <h2>Release-Verlauf</h2>
          <p>Änderungsinformationen stammen nur aus offiziellen GitHub-Releases.</p>
        </div>
        {history.length === 0 ? (
          <div className="plugin-notice">
            Für diesen Indexeintrag sind noch keine Release-Metadaten abrufbar.
            Das Paket bleibt nur als verifizierter Indexeintrag sichtbar.
          </div>
        ) : (
          <ol className="plugin-release-list">
            {history.map((release) => (
              <li key={`${release.tag}-${release.published_at}`}>
                <div>
                  <span className="plugin-version">v{release.plugin.version}</span>
                  <time dateTime={release.published_at}>
                    {new Date(release.published_at).toLocaleDateString("de-DE")}
                  </time>
                </div>
                <h3>{release.name}</h3>
                <p>
                  {release.notes ||
                    "Im Release wurden keine zusätzlichen Angaben hinterlegt."}
                </p>
                <div className="plugin-release-actions">
                  <a href={release.plugin.download_url} download>
                    Paket v{release.plugin.version} herunterladen
                  </a>
                  <a href={release.release_url}>Release auf GitHub öffnen ↗</a>
                </div>
              </li>
            ))}
          </ol>
        )}
      </section>
    </main>
  );
}
