//! The files that announce the overview search provider say what the engine
//! serves, and ship it switched off.

use std::path::PathBuf;

use compass::shell_search::{BUS_NAME, OBJECT_PATH};

fn packaging(path: &str) -> String {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../packaging");
    std::fs::read_to_string(root.join(path)).unwrap()
}

#[test]
fn the_ini_names_what_the_engine_serves_and_is_default_disabled() {
    let ini = packaging("gnome-shell/org.tunaos.compass.search-provider.ini");
    let info = compass_search_provider::parse_provider("org.tunaos.compass.search-provider", &ini)
        .unwrap();
    assert_eq!(info.bus_name, BUS_NAME);
    assert_eq!(info.object_path, OBJECT_PATH);
    assert_eq!(info.version, compass_search_provider::SUPPORTED_VERSION);
    assert_eq!(
        info.desktop_id.as_deref(),
        Some("org.tunaos.compass.desktop")
    );
    assert!(info.default_disabled, "the provider must ship switched off");
    assert!(
        ini.lines()
            .any(|line| line.trim() == "DefaultDisabled=true"),
        "the provider must ship switched off"
    );
}

#[test]
fn the_bus_can_start_compass_for_the_provider() {
    let service = packaging("dbus/org.tunaos.compass.SearchProvider.service");
    assert!(service.contains(&format!("Name={BUS_NAME}\n")));
    assert!(service.contains("Exec=compass start --hidden\n"));
}

#[test]
fn the_flatpak_can_own_the_name_with_no_new_permission() {
    let manifest = packaging("flatpak/org.tunaos.compass.yaml");
    assert!(manifest.contains("--own-name=org.tunaos.compass.*"));
    assert!(BUS_NAME.starts_with("org.tunaos.compass."));
}
