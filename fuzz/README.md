# Fuzz targets

| Target | What it feeds arbitrary bytes to |
| --- | --- |
| `extension_manifest` | `serde_json`, then `ExtensionManifest::from_json` |

You need `cargo install cargo-fuzz`. From this directory, which picks up the pinned nightly:

```sh
cargo fuzz run extension_manifest -- -runs=100000
```
