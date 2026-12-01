import { Buffer } from "node:buffer";

export const MAX_PLUGIN_UPLOAD_BYTES = 4 * 1024 * 1024;
const MAX_MULTIPART_BYTES = MAX_PLUGIN_UPLOAD_BYTES + 128 * 1024;
const MAX_DESCRIPTION_BYTES = 4000;
const MAX_DISPOSITION_BYTES = 16 * 1024;

export class PluginUploadError extends Error {
  constructor(
    message: string,
    readonly status: number,
  ) {
    super(message);
    this.name = "PluginUploadError";
  }
}

export interface ParsedPluginUpload {
  packageBytes: Buffer;
  filename: string;
  description: string;
}

export async function parsePluginUpload(request: Request): Promise<ParsedPluginUpload> {
  const contentType = request.headers.get("content-type") ?? "";
  const boundary = multipartBoundary(contentType);
  const body = await readRequestBody(request, MAX_MULTIPART_BYTES);
  const delimiter = Buffer.from(`--${boundary}`, "utf8");
  if (!body.subarray(0, delimiter.length).equals(delimiter)) {
    throw new PluginUploadError("Multipart-Body beginnt ungültig", 400);
  }
  let cursor = delimiter.length;
  expectLineBreak(body, cursor);
  cursor += 2;
  let packagePart: Buffer | null = null;
  let filename = "";
  let description: string | null = null;
  while (true) {
    const headerEnd = body.indexOf(Buffer.from("\r\n\r\n"), cursor);
    if (
      headerEnd < 0 ||
      headerEnd - cursor <= 0 ||
      headerEnd - cursor > MAX_DISPOSITION_BYTES
    ) {
      throw new PluginUploadError("Multipart-Header ist ungültig oder zu groß", 400);
    }
    const headers = parsePartHeaders(body.subarray(cursor, headerEnd));
    const disposition = headers.get("content-disposition");
    if (!disposition) {
      throw new PluginUploadError("Multipart-Feld besitzt keine Content-Disposition", 400);
    }
    const parsedDisposition = parseDisposition(disposition);
    const dataStart = headerEnd + 4;
    const separator = Buffer.concat([Buffer.from("\r\n"), delimiter]);
    const dataEnd = body.indexOf(separator, dataStart);
    if (dataEnd < 0) {
      throw new PluginUploadError("Multipart-Feld ist nicht abgeschlossen", 400);
    }
    const value = body.subarray(dataStart, dataEnd);
    if (parsedDisposition.name === "package") {
      if (packagePart !== null || !parsedDisposition.filename) {
        throw new PluginUploadError("Genau eine .wsd-Datei ist erforderlich", 400);
      }
      if (
        parsedDisposition.filename !== parsedDisposition.filename.replace(/.*[/\\]/, "") ||
        parsedDisposition.filename.length > 180 ||
        !/\.wsd$/i.test(parsedDisposition.filename)
      ) {
        throw new PluginUploadError("Dateiname muss auf .wsd enden", 400);
      }
      if (value.length === 0 || value.length > MAX_PLUGIN_UPLOAD_BYTES) {
        throw new PluginUploadError("Plugin-Datei ist leer oder größer als 4 MiB", 413);
      }
      packagePart = value;
      filename = parsedDisposition.filename;
    } else if (parsedDisposition.name === "description") {
      if (description !== null || parsedDisposition.filename) {
        throw new PluginUploadError("Beschreibung ist doppelt oder kein Textfeld", 400);
      }
      if (value.length > MAX_DESCRIPTION_BYTES) {
        throw new PluginUploadError("Beschreibung ist zu lang", 413);
      }
      description = decodeUtf8(value, "Beschreibung");
    } else {
      throw new PluginUploadError("Multipart enthält ein unbekanntes Feld", 400);
    }
    cursor = dataEnd + 2 + delimiter.length;
    if (body.subarray(cursor, cursor + 2).toString("latin1") === "--") {
      cursor += 2;
      if (cursor < body.length && body.subarray(cursor, cursor + 2).toString("latin1") === "\r\n") {
        cursor += 2;
      }
      if (cursor !== body.length) {
        throw new PluginUploadError("Multipart enthält Daten nach dem Ende", 400);
      }
      break;
    }
    expectLineBreak(body, cursor);
    cursor += 2;
  }
  if (!packagePart) {
    throw new PluginUploadError("Es wurde keine Plugin-Datei hochgeladen", 400);
  }
  return {
    packageBytes: packagePart,
    filename,
    description: description?.trim() ?? "",
  };
}

function multipartBoundary(contentType: string): string {
  const match =
    /^multipart\/form-data\s*;\s*boundary=(?:"([^"\r\n]{1,70})"|([A-Za-z0-9'()+_,\-.\/:=?]{1,70}))\s*$/i.exec(
      contentType,
    );
  const boundary = match?.[1] ?? match?.[2];
  if (!boundary || /[\r\n]/.test(boundary)) {
    throw new PluginUploadError("Content-Type muss multipart/form-data mit Boundary sein", 415);
  }
  return boundary;
}

async function readRequestBody(request: Request, maximum: number): Promise<Buffer> {
  const declared = Number(request.headers.get("content-length"));
  if (Number.isFinite(declared) && declared > maximum) {
    throw new PluginUploadError("Upload-Request ist größer als 4 MiB", 413);
  }
  if (!request.body) throw new PluginUploadError("Upload-Body fehlt", 400);
  const reader = request.body.getReader();
  const chunks: Buffer[] = [];
  let received = 0;
  try {
    while (true) {
      const part = await reader.read();
      if (part.done) break;
      received += part.value.byteLength;
      if (received > maximum) {
        await reader.cancel();
        throw new PluginUploadError("Upload-Request ist größer als 4 MiB", 413);
      }
      chunks.push(Buffer.from(part.value));
    }
  } finally {
    reader.releaseLock();
  }
  return Buffer.concat(chunks, received);
}

function parsePartHeaders(bytes: Buffer): Map<string, string> {
  const lines = decodeUtf8(bytes, "Multipart-Header")
    .split("\r\n")
    .filter(Boolean);
  const result = new Map<string, string>();
  for (const line of lines) {
    const separator = line.indexOf(":");
    if (separator <= 0) throw new PluginUploadError("Multipart-Header ist ungültig", 400);
    const name = line.slice(0, separator).trim().toLowerCase();
    const value = line.slice(separator + 1).trim();
    if (!/^[a-z0-9-]+$/.test(name) || result.has(name)) {
      throw new PluginUploadError("Multipart-Header ist doppelt oder ungültig", 400);
    }
    result.set(name, value);
  }
  return result;
}

function parseDisposition(value: string): { name: string; filename?: string } {
  if (!/^form-data(?:\s*;|$)/i.test(value)) {
    throw new PluginUploadError("Multipart-Disposition ist nicht form-data", 400);
  }
  const name = quotedParameter(value, "name");
  const filename = quotedParameter(value, "filename", true);
  if (!name || name.length > 100 || filename?.includes("\u0000")) {
    throw new PluginUploadError("Multipart-Feldname ist ungültig", 400);
  }
  return filename === undefined ? { name } : { name, filename };
}

function quotedParameter(
  disposition: string,
  name: string,
  optional = false,
): string | undefined {
  const escaped = name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const match = new RegExp(`(?:^|;)\\s*${escaped}="((?:[^"\\\\\\r\\n]|\\\\.)*)"`, "i").exec(
    disposition,
  );
  if (!match) {
    if (optional) return undefined;
    return undefined;
  }
  return match[1].replace(/\\(.)/g, "$1");
}

function expectLineBreak(body: Buffer, offset: number): void {
  if (body.subarray(offset, offset + 2).toString("latin1") !== "\r\n") {
    throw new PluginUploadError("Multipart-Zeilenende ist ungültig", 400);
  }
}

function decodeUtf8(bytes: Uint8Array, label: string): string {
  try {
    return new TextDecoder("utf-8", { fatal: true }).decode(bytes);
  } catch {
    throw new PluginUploadError(`${label} ist kein gültiges UTF-8`, 400);
  }
}
