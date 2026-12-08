fn main() {
    // App commands get `allow-<command>` permissions, so each window can be
    // given only the commands it needs (see capabilities/).
    let manifest = tauri_build::AppManifest::new().commands(&[
        "list_profiles",
        "save_profiles",
        "connected",
        "connect",
        "forward_port",
        "list_forwards",
        "close_forward",
    ]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest))
        .expect("failed to run tauri-build");
}
