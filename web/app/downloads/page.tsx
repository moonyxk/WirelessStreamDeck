import { getLatestRelease } from "@/lib/releases";

export const dynamic = "force-dynamic";

export default async function DownloadsPage() {
  const release = await getLatestRelease();

  return (
    <main className="downloads-page">
      <div className="section-heading">
        <span>Neueste Pakete</span>
        <h1>Wireless Stream Deck herunterladen</h1>
        <p>
          {release
            ? `${release.name || release.tag} · ${new Date(release.published_at).toLocaleDateString("de-DE")}`
            : "Die Release-Daten konnten gerade nicht geladen werden."}
        </p>
      </div>

      {release ? (
        <div className="download-list">
          {release.assets.map((asset) => (
            <a href={asset.url} key={asset.name} className="download-card">
              <span>{asset.name}</span>
              <small>{formatBytes(asset.size)}</small>
              <b aria-hidden="true">↘</b>
            </a>
          ))}
        </div>
      ) : (
        <a
          className="button primary"
          href="https://github.com/moonyxk/WirelessStreamDeck/releases"
        >
          Releases auf GitHub öffnen
        </a>
      )}
    </main>
  );
}

function formatBytes(bytes: number): string {
  if (bytes < 1024 * 1024) {
    return `${Math.round(bytes / 1024)} KB`;
  }
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}
