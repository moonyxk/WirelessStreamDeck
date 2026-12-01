import Link from "next/link";

const steps = [
  ["01", "Raum starten", "Der Host erzeugt einen zufälligen Raumschlüssel."],
  ["02", "Gerät koppeln", "Ein sechsstelliger Code gilt zehn Minuten und einmal."],
  ["03", "Tasten teilen", "Layout, Eingaben und Status laufen Ende-zu-Ende verschlüsselt."],
];

const features = [
  ["Ein Programm", "Host, Client und User teilen dieselbe Rust-App."],
  ["Physisch + virtuell", "Original, MK.2, Mini, XL, Neo und + inklusive Ersatz-Deck."],
  ["Lokale Aktionen", "Hotkeys, OBS, Medien, System und Integrationen laufen nur beim Host."],
  ["E2E by default", "Supabase transportiert verschlüsselte Nachrichten statt Klartext-Layouts."],
];

export default function HomePage() {
  return (
    <main>
      <section className="hero">
        <div className="eyebrow">Dein Stream Deck. Nicht mehr am Kabel gebunden.</div>
        <h1>
          Tasten im Wohnzimmer.
          <br />
          Aktionen am Gaming-PC.
        </h1>
        <p className="hero-copy">
          Wireless Stream Deck verbindet physische und virtuelle Decks mit einem
          einzelnen Host. Pairing per Code, Live-Sync und lokale Ausführung halten
          den Aufbau schlank.
        </p>
        <div className="hero-actions">
          <Link className="button primary" href="/downloads">
            Downloads
          </Link>
          <Link className="button secondary" href="/plugins">
            Plugins entdecken
          </Link>
          <a className="button secondary" href="https://github.com/moonyxk/WirelessStreamDeck">
            Projekt ansehen
          </a>
        </div>
        <div className="deck-preview" aria-label="Vorschau eines Stream-Deck-Rasters">
          {Array.from({ length: 15 }, (_, index) => (
            <div className={`preview-key key-${index % 6}`} key={index}>
              <span>{index === 0 ? "LIVE" : index === 6 ? "SCENE" : ""}</span>
            </div>
          ))}
        </div>
      </section>

      <section className="section">
        <div className="section-heading">
          <span>So funktioniert es</span>
          <h2>Drei Schritte vom Dock ins Netzwerk.</h2>
        </div>
        <ol className="step-grid">
          {steps.map(([number, title, copy]) => (
            <li key={number}>
              <span className="step-number">{number}</span>
              <h3>{title}</h3>
              <p>{copy}</p>
            </li>
          ))}
        </ol>
      </section>

      <section className="section feature-section">
        <div className="section-heading">
          <span>Produktansatz</span>
          <h2>Ein Host. Beliebig viele Decks und Bearbeiter.</h2>
        </div>
        <div className="feature-grid">
          {features.map(([title, copy]) => (
            <article key={title}>
              <div className="feature-dot" />
              <h3>{title}</h3>
              <p>{copy}</p>
            </article>
          ))}
        </div>
      </section>
    </main>
  );
}
