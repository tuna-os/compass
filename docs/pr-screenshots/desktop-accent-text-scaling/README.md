# Desktop accent and text scaling

Captured with the headless Iced/wgpu renderer (`iced_test::Simulator`, 760 × 480
logical pixels). A throwaway test built a launcher like `tests/screenshots.rs`,
fed it `Message::InterfaceChanged` (the messages the Settings portal watcher
sends), and typed "te":

- `light-blue-default.png`: no desktop accent, Adwaita blue.
- `light-green.png`: `accent-color` green.
- `dark-purple.png`: `accent-color` purple, dark.
- `dark-orange-large-text.png`: orange with `text-scaling-factor` 1.25 (Large Text).

These are headless evidence, not GNOME or Flatpak screenshots. The machine had
no Adwaita Sans or Cantarell, so the text is in the fallback font.
