"use strict";

const assert = require("node:assert/strict");
const path = require("node:path");
const test = require("node:test");

const { binaryPath, packageName } = require("../bin/wsd-plugin.js");

test("selects every supported plugin platform package", () => {
  assert.equal(packageName("linux", "x64"), "wsd-plugin-linux-x64");
  assert.equal(packageName("win32", "arm64"), "wsd-plugin-win32-arm64");
  assert.equal(packageName("darwin", "x64"), "wsd-plugin-darwin-x64");
  assert.throws(() => packageName("linux", "ia32"), /no binary/);
});

test("resolves the plugin executable", () => {
  const manifest = path.join(
    path.sep,
    "workspace",
    "node_modules",
    "wsd-plugin-linux-x64",
    "package.json",
  );
  assert.equal(
    binaryPath("wsd-plugin-linux-x64", "linux", () => manifest),
    path.join(path.dirname(manifest), "bin", "wsd-plugin"),
  );
});

test("reports omitted plugin platform dependencies", () => {
  assert.throws(
    () =>
      binaryPath("wsd-plugin-linux-x64", "linux", () => {
        throw new Error("not found");
      }),
    /--no-optional/,
  );
});
