#!/usr/bin/env node

import { chmod, copyFile, cp, mkdir, readFile, writeFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";

const targets = {
  "aarch64-apple-darwin": ["darwin", "arm64"],
  "x86_64-apple-darwin": ["darwin", "x64"],
  "aarch64-unknown-linux-musl": ["linux", "arm64"],
  "armv7-unknown-linux-musleabihf": ["linux", "arm"],
  "x86_64-unknown-linux-musl": ["linux", "x64"],
  "aarch64-pc-windows-msvc": ["win32", "arm64"],
  "x86_64-pc-windows-msvc": ["win32", "x64"],
};

const repository = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "..",
);
const product = optionalArgument("--package") ?? "wireless-stream-deck";
const target = argument("--target");
const output = path.resolve(argument("--output") ?? "npm-stage");
const platform = targets[target];
if (!platform) {
  throw new Error(`unsupported TUI target: ${target}`);
}

const [os, cpu] = platform;
const packageName = `${product}-${os}-${cpu}`;
const version = (await readFile(path.join(repository, "version.txt"), "utf8")).trim();
const extension = os === "win32" ? ".exe" : "";
const executable = `${product}${extension}`;
const binary = path.join(
  repository,
  "target",
  target,
  "release",
  executable,
);
const packageDirectory = path.join(output, packageName);
const binDirectory = path.join(packageDirectory, "bin");
await mkdir(binDirectory, { recursive: true });
await copyFile(binary, path.join(binDirectory, executable));
if (os !== "win32") {
  await chmod(path.join(binDirectory, executable), 0o755);
}
const manifest = {
  name: packageName,
  version,
  description:
    product === "wsd-plugin"
      ? `Wireless Stream Deck plugin CLI binary for ${os}/${cpu}`
      : `Wireless Stream Deck TUI binary for ${os}/${cpu}`,
  repository: {
    type: "git",
    url: "git+https://github.com/moonyxk/WirelessStreamDeck.git",
  },
  license: "MIT OR Apache-2.0",
  os: [os],
  cpu: [cpu],
  files: ["bin", "LICENSE-MIT", "LICENSE-APACHE", "licenses"],
  publishConfig: {
    access: "public",
  },
};
await copyFile(
  path.join(repository, "LICENSE-MIT"),
  path.join(packageDirectory, "LICENSE-MIT"),
);
await copyFile(
  path.join(repository, "LICENSE-APACHE"),
  path.join(packageDirectory, "LICENSE-APACHE"),
);
await cp(path.join(repository, "licenses"), path.join(packageDirectory, "licenses"), {
  recursive: true,
});
await writeFile(
  path.join(packageDirectory, "package.json"),
  `${JSON.stringify(manifest, null, 2)}\n`,
);
console.log(packageDirectory);

function argument(name) {
  const index = process.argv.indexOf(name);
  if (index < 0 || !process.argv[index + 1]) {
    if (name === "--output") return undefined;
    throw new Error(`missing ${name}`);
  }
  return process.argv[index + 1];
}

function optionalArgument(name) {
  const index = process.argv.indexOf(name);
  return index < 0 ? undefined : process.argv[index + 1];
}
