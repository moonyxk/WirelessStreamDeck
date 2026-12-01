#!/usr/bin/env node

import { chmod, cp, mkdir, rm } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";

const repository = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "..",
);
const product = argument("--package") ?? "wireless-stream-deck";
const positionalOutput =
  process.argv[2]?.startsWith("--") === false ? process.argv[2] : undefined;
const output = path.resolve(
  argument("--output") ?? positionalOutput ?? "npm-main",
);
const destination = path.join(output, product);

await rm(destination, { force: true, recursive: true });
await mkdir(destination, { recursive: true });
await cp(
  path.join(repository, "npm", product),
  destination,
  { recursive: true },
);
await chmod(
  path.join(destination, "bin", product === "wsd-plugin" ? "wsd-plugin.js" : "wsd.js"),
  0o755,
);
await cp(
  path.join(repository, "LICENSE-MIT"),
  path.join(destination, "LICENSE-MIT"),
);
await cp(
  path.join(repository, "LICENSE-APACHE"),
  path.join(destination, "LICENSE-APACHE"),
);
await cp(
  path.join(repository, "licenses"),
  path.join(destination, "licenses"),
  { recursive: true },
);
console.log(destination);

function argument(name) {
  const index = process.argv.indexOf(name);
  return index < 0 ? undefined : process.argv[index + 1];
}
