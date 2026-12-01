import type { Metadata } from "next";
import { cookies } from "next/headers";
import Link from "next/link";
import { redirect } from "next/navigation";

import {
  SESSION_COOKIE,
  adminConfigFromEnvironment,
  verifySession,
} from "@/lib/auth";

import { PluginUploadForm } from "./upload-form";

export const dynamic = "force-dynamic";

export const metadata: Metadata = {
  title: "Plugin veröffentlichen · Wireless Stream Deck",
  robots: { index: false, follow: false },
  referrer: "no-referrer",
};

export default async function PluginUploadPage() {
  const allowed = await isAdmin();
  if (!allowed) redirect("/auth");
  return (
    <main className="plugins-page plugin-upload-page">
      <Link className="plugin-back" href="/plugins">
        ← Zur Galerie
      </Link>
      <div className="section-heading">
        <span>Administration</span>
        <h1>Offizielles Plugin veröffentlichen</h1>
        <p>
          Das Paket wird serverseitig vollständig geprüft und nur bei einer
          offiziellen Ed25519-Signatur als unveränderlicher GitHub-Release
          veröffentlicht.
        </p>
      </div>
      <div className="plugin-upload-grid">
        <PluginUploadForm />
        <aside className="plugin-upload-rules">
          <h2>Veröffentlichungsregeln</h2>
          <ul>
            <li>Höchstens 4 MiB über diese Vercel-Seite.</li>
            <li>Flaches ZIP ohne Pfad-Traversal, Symlinks oder Duplikate.</li>
            <li>Hashes, TOML-Manifest und Ed25519-Signatur müssen passen.</li>
            <li>Der Signaturschlüssel muss mit WSD_PLUGIN_PUBKEY übereinstimmen.</li>
          </ul>
          <p>
            Größere Pakete gehören in die CI des offiziellen Plugin-Repositories.
            Die Desktop-App prüft den Download trotzdem erneut.
          </p>
        </aside>
      </div>
    </main>
  );
}

async function isAdmin(): Promise<boolean> {
  try {
    const store = await cookies();
    return Boolean(
      verifySession(
        adminConfigFromEnvironment(),
        store.get(SESSION_COOKIE)?.value,
        new Date(),
      ),
    );
  } catch {
    return false;
  }
}
