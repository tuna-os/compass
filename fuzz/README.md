# Fuzz targets

| Target | What it feeds arbitrary bytes to |
| --- | --- |
| `extension_manifest` | `serde_json`, then `ExtensionManifest::from_json` |
| `xdg_desktop_entry` | Lossy UTF-8 input to the desktop-entry reader and typed parser, localized-key suffixes, parsed Exec values/actions, and per-value conversions |
| `script_command` | Lossy UTF-8 script text to `ScriptCommand::parse`, and word lists to `shebang_interpreter` |
| `script_output` | `parse_color` on raw bytes, and lossy UTF-8 script output through the `Tokenizer`, which must end with a cursor that only moves forward |
| `xbel` | Lossy UTF-8 input to `bookmarks::parse`, then `from_file_uri` on each href and `serialize` on the result |

You need `cargo install cargo-fuzz`. From this directory, which picks up the pinned nightly:

```sh
cargo fuzz run extension_manifest -- -runs=100000
cargo fuzz run xdg_desktop_entry -- -runs=100000
cargo fuzz run script_command -- -runs=100000
cargo fuzz run script_output -- -runs=100000
cargo fuzz run xbel -- -runs=100000
```
