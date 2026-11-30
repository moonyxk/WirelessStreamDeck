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
    throw new Error(
      `Wireless Stream Deck has no TUI binary for ${platform}/${arch}.`,
    );
  }
  return `wireless-stream-deck-${platformPackage}`;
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
      `The optional package ${dependency} is missing. Reinstall wireless-stream-deck without --no-optional.`,
    );
  }
  const executable =
    platform === "win32"
      ? "wireless-stream-deck.exe"
      : "wireless-stream-deck";
  return path.join(path.dirname(manifest), "bin", executable);
}

function run(argv = process.argv.slice(2)) {
  const executable = binaryPath();
  const result = spawnSync(executable, argv, {
    stdio: "inherit",
    windowsHide: false,
  });
  if (result.error) {
    throw result.error;
  }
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
    console.error(`wireless-stream-deck: ${error.message}`);
    process.exitCode = 1;
  }
}

module.exports = { binaryPath, packageName, run };
