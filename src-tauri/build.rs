fn main() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    let sources_path = root.join("config/distribution.sources.json");
    println!("cargo:rerun-if-changed={}", sources_path.display());
    let sources: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&sources_path).unwrap()).unwrap();
    let allowed_root = root.join("config/mods").canonicalize().unwrap();
    let mut code = String::from("const BUNDLED_MOD_ARTIFACTS: &[(&str, &[u8])] = &[\n");
    for source in sources["files"].as_array().unwrap() {
        if source["sourceType"] != "bundled" {
            continue;
        }
        let source_path = root
            .join(source["sourcePath"].as_str().unwrap())
            .canonicalize()
            .unwrap();
        assert!(
            source_path.starts_with(&allowed_root),
            "Bundled mod is outside config/mods"
        );
        println!("cargo:rerun-if-changed={}", source_path.display());
        code.push_str(&format!(
            "({:?}, include_bytes!({:?})),\n",
            source["targetPath"].as_str().unwrap(),
            source_path.to_str().unwrap()
        ));
    }
    code.push_str("];\n");
    let display_path = root.join("config/mod-display.json");
    println!("cargo:rerun-if-changed={}", display_path.display());
    let displays: serde_json::Value =
        serde_json::from_slice(&std::fs::read(display_path).unwrap()).unwrap();
    let assets_root = root.join("src/assets").canonicalize().unwrap();
    code.push_str("const BUNDLED_MOD_DISPLAY: &[(&str, &str, &[u8])] = &[\n");
    for (id, display) in displays.as_object().unwrap() {
        let icon_path = root
            .join(display["icon"].as_str().unwrap())
            .canonicalize()
            .unwrap();
        assert!(
            icon_path.starts_with(&assets_root),
            "Mod display icon is outside src/assets"
        );
        println!("cargo:rerun-if-changed={}", icon_path.display());
        code.push_str(&format!(
            "({:?}, {:?}, include_bytes!({:?})),\n",
            id,
            display.to_string(),
            icon_path.to_str().unwrap()
        ));
    }
    code.push_str("];\n");
    std::fs::write(
        std::path::Path::new(&std::env::var_os("OUT_DIR").unwrap()).join("bundled_mods.rs"),
        code,
    )
    .unwrap();
    #[cfg(windows)]
    {
        tauri_build::build();
        // The WebView2 smoke test also needs the Common Controls v6 manifest.
        let out = std::env::var("OUT_DIR").unwrap();
        println!("cargo:rustc-link-arg-examples={out}/resource.lib");
    }
}
