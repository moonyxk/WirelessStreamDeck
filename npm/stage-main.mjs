#!/usr/bin/env node

import { chmod, cp, mkdir, rm } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";

const repository = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "..",
);
const output = path.resolve(process.argv[2] ?? "npm-main");
const destination = path.join(output, "wireless-stream-deck");

await rm(destination, { force: true, recursive: true });
await mkdir(destination, { recursive: true });
await cp(
  path.join(repository, "npm", "wireless-stream-deck"),
  destination,
  { recursive: true },
);
await chmod(path.join(destination, "bin", "wsd.js"), 0o755);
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
