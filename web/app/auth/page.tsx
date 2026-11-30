import type { Metadata } from "next";
import { cookies } from "next/headers";

import {
  SESSION_COOKIE,
  adminConfigFromEnvironment,
  parseDebugCallback,
  verifySession,
  type AdminSession,
} from "@/lib/auth";

export const dynamic = "force-dynamic";

export const metadata: Metadata = {
  title: "Admin-Anmeldung · Wireless Stream Deck",
  robots: { index: false, follow: false },
  referrer: "no-referrer",
};

const ERRORS: Record<string, string> = {
  invalid: "Benutzername oder Passwort ist falsch.",
  rate_limited: "Zu viele Versuche. Warte eine Minute und versuche es erneut.",
  callback: "Die Rücksprungadresse der App ist ungültig. Starte die Anmeldung in der App erneut mit F8.",
  unavailable: "Die Admin-Anmeldung ist auf diesem Server nicht eingerichtet.",
};

type SearchParams = Record<string, string | string[] | undefined>;

export default async function AuthPage({
  searchParams,
}: {
  searchParams: Promise<SearchParams>;
}) {
  const params = await searchParams;
  const callback = single(params.callback);
  const state = single(params.state);
  const error = single(params.error);
  const debug = callback !== undefined || state !== undefined;
  const debugTarget = debug ? parseDebugCallback(callback, state) : null;
  const session = await currentSession();
  const message = error ? ERRORS[error] : undefined;

  return (
    <main className="auth-page">
      <div className="section-heading">
        <span>{debug ? "Debug-Modus" : "Administration"}</span>
        <h1>Admin-Anmeldung</h1>
        <p>
          {debug
            ? "Melde dich an, um den Debug-Modus der App freizuschalten. Danach geht es automatisch zurück zur App."
            : "Anmeldung für Administratoren von Wireless Stream Deck."}
        </p>
      </div>

      {message ? (
        <p className="auth-notice" role="alert">
          {message}
        </p>
      ) : null}

      {debug && !debugTarget ? (
        <p className="auth-notice" role="alert">
          {ERRORS.callback}
        </p>
      ) : session && !debug ? (
        <div className="auth-card">
          <p>
            Angemeldet als <b>{session.sub}</b> bis{" "}
            {new Date(session.exp * 1000).toLocaleString("de-DE")}.
          </p>
          <form method="post" action="/api/auth/logout">
            <button className="button secondary" type="submit">
              Abmelden
            </button>
          </form>
        </div>
      ) : (
        <form className="auth-card" method="post" action="/api/auth/login">
          <label>
            <span>Benutzername</span>
            <input name="username" autoComplete="username" required maxLength={200} />
          </label>
          <label>
            <span>Passwort</span>
            <input
              name="password"
              type="password"
              autoComplete="current-password"
              required
              maxLength={500}
            />
          </label>
          {debugTarget ? (
            <>
              <input type="hidden" name="callback" value={debugTarget.url.toString()} />
              <input type="hidden" name="state" value={debugTarget.state} />
            </>
          ) : null}
          <button className="button primary" type="submit">
            {debugTarget ? "Anmelden und zur App zurück" : "Anmelden"}
          </button>
        </form>
      )}
    </main>
  );
}

function single(value: string | string[] | undefined): string | undefined {
  return Array.isArray(value) ? value[0] : value;
}

async function currentSession(): Promise<AdminSession | null> {
  try {
    const store = await cookies();
    return verifySession(
      adminConfigFromEnvironment(),
      store.get(SESSION_COOKIE)?.value,
      new Date(),
    );
  } catch {
    return null;
  }
}
