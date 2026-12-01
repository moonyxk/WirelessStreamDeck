🌐 [[Deutsch|Plugins]] · **English**

# Plugins

## Install

Plugins ship as a single `.wsd` file. On the host:

1. Double-click the file, drop it on the app window, or enter its path under
   **Settings → Plugins**.
2. Review the name, version, signature and capabilities in the dialog.
3. Select **Install plugin**.

Only the Host role may install plugins. Existing unpacked plugin directories
remain loadable, but directory installation is no longer available in the
normal UI.

## Signature status

- **Official:** a valid Ed25519 signature from a publisher key embedded in
  the app build.
- **Unknown publisher:** a valid signature whose key is unknown to this build.
- **Unsigned:** no `signature.json` is present.

Unknown and unsigned packages may be installed after explicit confirmation.
Corrupt archives, wrong hashes and invalid signatures are rejected. Archives
are limited to 20 MiB and accept only known flat entries; traversal and
symlinks are blocked.

## Develop plugins

```powershell
wsd-plugin new my-plugin
cd my-plugin
wsd-plugin build
wsd-plugin pack
wsd-plugin verify my-plugin-0.1.0.wsd
```

`build` creates a WASI Preview 2 component with
`cargo build --release --target wasm32-wasip2`; `pack` creates the `.wsd`.
Signing is optional:

```powershell
wsd-plugin keygen --output C:\secure\wsd-plugin-signing.key
wsd-plugin sign my-plugin-0.1.0.wsd --key C:\secure\wsd-plugin-signing.key
```

The private key is never printed; the command only writes it to the requested
path. Do not store it in the project or repository. See the
[plugin API](../../plugin/plugin-api.md) for the technical format.

Capability approval, the gallery and official plugins from
[#11](https://github.com/moonyxk/WirelessStreamDeck/issues/11) /
[#13](https://github.com/moonyxk/WirelessStreamDeck/issues/13) are not part of
this version.
