import type { Metadata } from "next";
import Link from "next/link";

import { capabilityLabels } from "@/lib/plugin-labels";
import {
  type PluginIndexEntry,
  formatPluginBytes,
  getPluginCatalog,
} from "@/lib/plugins";

export const revalidate = 600;

export const metadata: Metadata = {
  title: "Plugin-Galerie · Wireless Stream Deck",
  description: "Offizielle Wireless-Stream-Deck-Plugins entdecken und herunterladen.",
};

export default async function PluginsPage() {
  try {
    const catalog = await getPluginCatalog();
    return (
      <main className="plugins-page">
        <div className="section-heading plugins-heading">
          <div>
            <span>Aus offizieller Quelle</span>
            <h1>Plugins für deinen Host.</h1>
            <p>
              Entdecke signierte Erweiterungen. Die Desktop-App lädt, prüft und
              bestätigt jedes Paket vor der Installation selbst.
            </p>
          </div>
          <Link className="button secondary" href="/plugins/upload">
            Als Admin veröffentlichen
          </Link>
        </div>

        {catalog.warnings.length > 0 ? (
          <div className="plugin-notice" role="status">
            GitHub konnte einen Teil der Metadaten nicht laden. Verifizierte
            Einträge bleiben sichtbar.
          </div>
        ) : null}

        {catalog.plugins.length === 0 && catalog.warnings.length > 0 ? (
          <div className="plugin-empty">
            <span className="plugin-empty-mark" aria-hidden="true">
              !
            </span>
            <h2>Metadaten konnten nicht vollständig geladen werden</h2>
            <p>
              Der Plugin-Index ist nicht eindeutig lesbar. Es werden keine
              vermeintlich vollständigen Ersatzdaten angezeigt.
            </p>
          </div>
        ) : catalog.plugins.length === 0 ? (
          <div className="plugin-empty">
            <span className="plugin-empty-mark" aria-hidden="true">
              +
            </span>
            <h2>Noch keine Plugins veröffentlicht</h2>
            <p>
              Der offizielle Index ist erreichbar und aktuell leer. Neue Releases
              erscheinen hier automatisch nach der nächsten Index-Aktualisierung.
            </p>
          </div>
        ) : (
          <div className="plugin-grid">
            {catalog.plugins.map((plugin) => (
              <PluginCard
                plugin={plugin}
                trust={catalog.signature_trust[plugin.id]}
                key={plugin.id}
              />
            ))}
          </div>
        )}
        <p className="plugin-source">
          Quelle: {catalog.repository} · Index wird alle 10 Minuten aktualisiert.
        </p>
      </main>
    );
  } catch {
    return (
      <main className="plugins-page">
        <div className="section-heading">
          <span>Offiziell & geprüft</span>
          <h1>Galerie vorübergehend nicht verfügbar.</h1>
          <p>
            Die Metadaten von GitHub konnten nicht sicher gelesen werden. Es
            werden bewusst keine ungeprüften oder zwischengespeicherten
            Ersatzdaten angezeigt.
          </p>
        </div>
        <a
          className="button primary"
          href="https://github.com/moonyxk/wsd-plugins/releases"
        >
          Releases auf GitHub öffnen
        </a>
      </main>
    );
  }
}
function PluginCard({
  plugin,
  trust,
}: {
  plugin: PluginIndexEntry;
  trust: "official" | "unknown";
}) {
  return (
    <article className="plugin-card">
      <div className="plugin-card-top">
        <div className="plugin-icon" aria-hidden="true">
          {plugin.icon_url ? (
            // GitHub is the only host allowed by the validated index.
            // eslint-disable-next-line @next/next/no-img-element
            <img src={plugin.icon_url} alt="" width={64} height={64} />
          ) : (
            <span>{plugin.name.slice(0, 1).toUpperCase()}</span>
          )}
        </div>
        <div>
          <div className="plugin-title-row">
            <h2>
              <Link href={`/plugins/${plugin.id}`}>{plugin.name}</Link>
            </h2>
            <span className="plugin-version">v{plugin.version}</span>
          </div>
          <code>{plugin.id}</code>
        </div>
      </div>
      <span className={`plugin-signature signature-${trust}`}>
        {trust === "official"
          ? "Offizieller Signaturschlüssel"
          : "Signaturstatus unbekannt"}
      </span>
      <p>{plugin.description || "Offizielles Plugin für Wireless Stream Deck."}</p>
      <ul className="plugin-capabilities" aria-label="Capabilities">
        {capabilityLabels(plugin.capabilities).map((capability) => (
          <li key={capability}>{capability}</li>
        ))}
      </ul>
      <div className="plugin-card-footer">
        <span>{formatPluginBytes(plugin.size)}</span>
        <a href={plugin.download_url} download>
          Paket herunterladen
        </a>
      </div>
    </article>
  );
}
