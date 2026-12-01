import type { Metadata } from "next";
import Link from "next/link";
import "./globals.css";

export const metadata: Metadata = {
  title: "Wireless Stream Deck",
  description:
    "Control an Elgato Stream Deck over the internet with end-to-end encrypted pairing.",
  metadataBase: new URL("https://github.com/moonyxk/WirelessStreamDeck"),
};

export default function RootLayout({
  children,
}: Readonly<{ children: React.ReactNode }>) {
  return (
    <html lang="de">
      <body>
        <header className="site-header">
          <Link className="brand" href="/">
            <span className="brand-mark" aria-hidden="true">
              <span />
              <span />
              <span />
              <span />
              <span />
              <span />
            </span>
            <span>Wireless Stream Deck</span>
          </Link>
          <nav aria-label="Hauptnavigation">
            <Link href="/plugins">Plugins</Link>
            <Link href="/downloads">Downloads</Link>
            <a href="https://github.com/moonyxk/WirelessStreamDeck">GitHub</a>
          </nav>
        </header>
        {children}
        <footer className="site-footer">
          <span>Open Source · MIT OR Apache-2.0</span>
          <span>Windows · Linux · macOS · Raspberry Pi</span>
          <a href="https://github.com/moonyxk/WirelessStreamDeck/issues/new?template=bug_report.yml">
            Fehler melden
          </a>
        </footer>
      </body>
    </html>
  );
}
