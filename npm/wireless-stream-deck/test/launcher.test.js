"use strict";

const assert = require("node:assert/strict");
const path = require("node:path");
const test = require("node:test");

const { binaryPath, packageName } = require("../bin/wsd.js");

test("selects every supported npm platform package", () => {
  assert.equal(packageName("linux", "x64"), "wireless-stream-deck-linux-x64");
  assert.equal(
    packageName("win32", "arm64"),
    "wireless-stream-deck-win32-arm64",
  );
  assert.equal(
    packageName("darwin", "arm64"),
    "wireless-stream-deck-darwin-arm64",
  );
  assert.throws(() => packageName("linux", "ia32"), /no TUI binary/);
});

test("resolves the package-local executable", () => {
  const manifest = path.join(
    path.sep,
    "workspace",
    "node_modules",
    "wireless-stream-deck-linux-x64",
    "package.json",
  );
  const executable = binaryPath(
    "wireless-stream-deck-linux-x64",
    "linux",
    () => manifest,
  );
  assert.equal(
    executable,
    path.join(path.dirname(manifest), "bin", "wireless-stream-deck"),
  );
});

test("reports omitted optional platform dependencies", () => {
  assert.throws(
    () =>
      binaryPath("wireless-stream-deck-linux-x64", "linux", () => {
        throw new Error("not found");
      }),
    /--no-optional/,
  );
});
