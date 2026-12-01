"use client";

import { useState, type FormEvent } from "react";

export function PluginUploadForm() {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [release, setRelease] = useState("");

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = new FormData(event.currentTarget);
    setBusy(true);
    setError("");
    setRelease("");
    try {
      const response = await fetch("/api/plugins", {
        method: "POST",
        body: form,
        credentials: "same-origin",
      });
      const payload = (await response.json()) as {
        error?: string;
        release_url?: string;
      };
      if (!response.ok || !payload.release_url) {
        throw new Error(payload.error || "Upload fehlgeschlagen");
      }
      setRelease(payload.release_url);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "Upload fehlgeschlagen");
    } finally {
      setBusy(false);
    }
  }

  return (
    <form className="plugin-upload-form" onSubmit={submit}>
      <label>
        <span>.wsd-Paket</span>
        <input
          type="file"
          name="package"
          accept=".wsd,application/octet-stream"
          required
          disabled={busy}
        />
        <small>Offiziell signiertes Paket, maximal 4 MiB.</small>
      </label>
      <label>
        <span>Beschreibung / Changelog</span>
        <textarea
          name="description"
          rows={5}
          maxLength={4000}
          disabled={busy}
          placeholder="Was macht diese Version?"
        />
      </label>
      {error ? (
        <p className="plugin-notice plugin-notice-error" role="alert">
          {error}
        </p>
      ) : null}
      {release ? (
        <p className="plugin-notice" role="status">
          Veröffentlicht: <a href={release}>{release}</a>
        </p>
      ) : null}
      <button className="button primary" type="submit" disabled={busy}>
        {busy ? "Prüfen und veröffentlichen …" : "Plugin veröffentlichen"}
      </button>
    </form>
  );
}
