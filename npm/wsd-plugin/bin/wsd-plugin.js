#!/usr/bin/env node

"use strict";

const { spawnSync } = require("node:child_process");
const path = require("node:path");

function packageName(platform = process.platform, arch = process.arch) {
  const supported = new Set([
    "darwin-arm64",
    "darwin-x64",
    "linux-arm",
    "linux-arm64",
    "linux-x64",
    "win32-arm64",
    "win32-x64",
  ]);
  const platformPackage = `${platform}-${arch}`;
  if (!supported.has(platformPackage)) {
    throw new Error(`wsd-plugin has no binary for ${platform}/${arch}.`);
  }
  return `wsd-plugin-${platformPackage}`;
}

function binaryPath(
  dependency = packageName(),
  platform = process.platform,
  resolve = require.resolve,
) {
  let manifest;
  try {
    manifest = resolve(`${dependency}/package.json`);
  } catch {
    throw new Error(
      `The optional package ${dependency} is missing. Reinstall wsd-plugin without --no-optional.`,
    );
  }
  return path.join(
    path.dirname(manifest),
    "bin",
    platform === "win32" ? "wsd-plugin.exe" : "wsd-plugin",
  );
}

function run(argv = process.argv.slice(2)) {
  const result = spawnSync(binaryPath(), argv, {
    stdio: "inherit",
    windowsHide: false,
  });
  if (result.error) throw result.error;
  if (result.signal) {
    process.kill(process.pid, result.signal);
    return;
  }
  process.exitCode = result.status ?? 1;
}

if (require.main === module) {
  try {
    run();
  } catch (error) {
    console.error(`wsd-plugin: ${error.message}`);
    process.exitCode = 1;
  }
}

module.exports = { binaryPath, packageName, run };
