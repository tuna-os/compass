# Fuzz targets

| Target | What it feeds arbitrary bytes to |
| --- | --- |
| `extension_manifest` | `serde_json`, then `ExtensionManifest::from_json` |
| `xdg_desktop_entry` | Lossy UTF-8 input to the desktop-entry reader and typed parser, localized-key suffixes, parsed Exec values/actions, and per-value conversions |

You need `cargo install cargo-fuzz`. From this directory, which picks up the pinned nightly:

```sh
cargo fuzz run extension_manifest -- -runs=100000
cargo fuzz run xdg_desktop_entry -- -runs=100000
```
