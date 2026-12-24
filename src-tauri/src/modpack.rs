use crate::*;

pub(crate) fn modpack_manifest_cache_path(data_directory: &Path, descriptor: &Value) -> PathBuf {
    data_directory
        .join("downloads")
        .join("modpack-manifests")
        .join(format!(
            "{}-{}.json",
            descriptor
                .get("version")
                .and_then(Value::as_str)
                .unwrap_or("modpack"),
            descriptor
                .get("sha256")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
        ))
}

pub(crate) fn modpack_file_cache_path(data_directory: &Path, file_entry: &Value) -> PathBuf {
    data_directory.join("downloads").join("modpack-files").join(
        file_entry
            .get("sha256")
            .and_then(Value::as_str)
            .unwrap_or("unknown"),
    )
}

pub(crate) fn release_archive_cache_path(
    data_directory: &Path,
    descriptor: &Value,
    fallback_name: &str,
) -> Result<PathBuf, String> {
    let file_name = descriptor
        .get("fileName")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .unwrap_or(fallback_name);
    let file_name_path = Path::new(file_name);
    let mut components = file_name_path.components();

    if !matches!(components.next(), Some(std::path::Component::Normal(_)))
        || components.next().is_some()
    {
        return Err(format!(
            "release archive 파일 이름이 올바르지 않습니다: {file_name}"
        ));
    }

    Ok(data_directory
        .join("downloads")
        .join("release-archives")
        .join(file_name))
}

pub(crate) fn launcher_release_archive_state_path(archive_key: &str) -> PathBuf {
    storage_root_path()
        .join("config")
        .join(format!("{archive_key}.json"))
}

pub(crate) fn legacy_release_archive_state_path(
    data_directory: &Path,
    archive_key: &str,
) -> PathBuf {
    data_directory
        .join("state")
        .join("release-archives")
        .join(format!("{archive_key}.json"))
}

pub(crate) fn migrate_legacy_release_archive_state(
    data_directory: &Path,
    archive_key: &str,
) -> Result<(), String> {
    let path = launcher_release_archive_state_path(archive_key);
    let legacy_path = legacy_release_archive_state_path(data_directory, archive_key);

    if path.exists() || !legacy_path.exists() {
        return Ok(());
    }

    ensure_parent_dir(&path)?;
    fs::rename(&legacy_path, &path).map_err(|error| {
        contextual_error(
            &format!(
                "release archive 상태 파일을 config 폴더로 이동하지 못했습니다 (from: {}, to: {})",
                display_path(&legacy_path),
                display_path(&path)
            ),
            error,
        )
    })?;

    if let Some(parent) = legacy_path.parent() {
        let _ = fs::remove_dir(parent);
    }
    let _ = fs::remove_dir(data_directory.join("state"));
    Ok(())
}

pub(crate) fn release_archive_signature(descriptor: &Value) -> Value {
    json!({
        "layoutVersion": 2,
        "version": descriptor.get("version").cloned().unwrap_or(Value::Null),
        "fileName": descriptor.get("fileName").cloned().unwrap_or(Value::Null),
        "url": descriptor.get("url").cloned().unwrap_or(Value::Null),
        "sha256": descriptor.get("sha256").cloned().unwrap_or(Value::Null),
        "size": descriptor.get("size").cloned().unwrap_or(Value::Null)
    })
}

pub(crate) fn validate_modpack_manifest(
    modpack_manifest: &Value,
    require_file_urls: bool,
) -> Result<(), String> {
    descriptor_size(modpack_manifest, "schemaVersion")?;
    descriptor_string(modpack_manifest, "id")?;
    descriptor_string(modpack_manifest, "version")?;
    descriptor_string(modpack_manifest, "minecraftVersion")?;
    descriptor_string(modpack_manifest, "loader")?;

    let files = modpack_manifest
        .get("files")
        .and_then(Value::as_array)
        .ok_or_else(|| "modpack manifest files 항목이 배열이 아닙니다.".to_string())?;

    for (index, file_entry) in files.iter().enumerate() {
        descriptor_string(file_entry, "path")
            .map_err(|error| format!("files[{index}]: {error}"))?;

        let kind = descriptor_string(file_entry, "kind")
            .map_err(|error| format!("files[{index}]: {error}"))?;

        if !matches!(
            kind,
            "mod" | "config" | "config-seed" | "shaderpack" | "resourcepack"
        ) {
            return Err(format!("지원하지 않는 modpack 파일 kind입니다: {kind}"));
        }

        if require_file_urls {
            descriptor_string(file_entry, "url")
                .map_err(|error| format!("files[{index}]: {error}"))?;
        }

        descriptor_string(file_entry, "sha256")
            .map_err(|error| format!("files[{index}]: {error}"))?;
        descriptor_size(file_entry, "size").map_err(|error| format!("files[{index}]: {error}"))?;

        if file_entry
            .get("required")
            .and_then(Value::as_bool)
            .is_none()
        {
            return Err(format!("files[{index}].required는 boolean이어야 합니다."));
        }
    }

    Ok(())
}

pub(crate) fn assert_compatible_modpack(
    server_manifest: &Value,
    launch_plan: &Value,
    descriptor: &Value,
    modpack_manifest: &Value,
) -> Result<(), String> {
    if modpack_manifest.get("version").and_then(Value::as_str)
        != descriptor.get("version").and_then(Value::as_str)
    {
        return Err("modpack manifest version이 distribution descriptor와 다릅니다.".to_string());
    }

    if modpack_manifest
        .get("minecraftVersion")
        .and_then(Value::as_str)
        != server_manifest
            .get("minecraftVersion")
            .and_then(Value::as_str)
    {
        return Err("modpack manifest Minecraft 버전이 server manifest와 다릅니다.".to_string());
    }

    if let Some(launch_minecraft_version) =
        launch_plan.get("minecraftVersion").and_then(Value::as_str)
    {
        if modpack_manifest
            .get("minecraftVersion")
            .and_then(Value::as_str)
            != Some(launch_minecraft_version)
        {
            return Err("modpack manifest Minecraft 버전이 launch-profile과 다릅니다.".to_string());
        }
    }

    if let Some(loader) = launch_plan.get("loader").and_then(Value::as_str) {
        if modpack_manifest.get("loader").and_then(Value::as_str) != Some(loader) {
            return Err("modpack manifest loader가 launch-profile과 다릅니다.".to_string());
        }
    }

    Ok(())
}

pub(crate) fn release_archive_target_root(
    bundle_root: &Path,
    archive_key: &str,
) -> Result<PathBuf, String> {
    match archive_key {
        "mods" => Ok(managed_file_allowed_root(bundle_root, "mod")),
        "config" => Ok(managed_file_allowed_root(bundle_root, "config")),
        "shaderpacks" => Ok(managed_file_allowed_root(bundle_root, "shaderpack")),
        _ => Err(format!("지원하지 않는 아카이브입니다: {archive_key}")),
    }
}

pub(crate) fn release_archive_root_prefixes(
    archive_key: &str,
) -> Result<&'static [&'static str], String> {
    match archive_key {
        "mods" => Ok(&["mods"]),
        "config" => Ok(&["config"]),
        "shaderpacks" => Ok(&["shaderpacks", "shaders"]),
        _ => Err(format!("지원하지 않는 아카이브입니다: {archive_key}")),
    }
}

pub(crate) fn release_archive_extraction_limits(
    archive_key: &str,
) -> Result<ZipExtractionLimits, String> {
    match archive_key {
        "mods" => Ok(ZipExtractionLimits {
            max_file_count: 80,
            max_entry_count: 96,
            max_path_depth: 8,
            max_uncompressed_size: 100 * 1024 * 1024,
        }),
        "config" => Ok(ZipExtractionLimits {
            max_file_count: 160,
            max_entry_count: 192,
            max_path_depth: 12,
            max_uncompressed_size: 20 * 1024 * 1024,
        }),
        "shaderpacks" => Ok(ZipExtractionLimits {
            max_file_count: 20,
            max_entry_count: 24,
            max_path_depth: 6,
            max_uncompressed_size: 30 * 1024 * 1024,
        }),
        _ => Err(format!("지원하지 않는 아카이브입니다: {archive_key}")),
    }
}

pub(crate) fn release_archive_already_installed(
    data_directory: &Path,
    target_root: &Path,
    archive_key: &str,
    descriptor: &Value,
) -> bool {
    let _ = migrate_legacy_release_archive_state(data_directory, archive_key);

    if !target_root.exists() {
        return false;
    }

    read_json_file(&launcher_release_archive_state_path(archive_key))
        .ok()
        .and_then(|state| state.get("descriptor").cloned())
        .is_some_and(|signature| signature == release_archive_signature(descriptor))
}

pub(crate) fn save_release_archive_state(
    archive_key: &str,
    descriptor: &Value,
    target_root: &Path,
) -> Result<(), String> {
    let path = launcher_release_archive_state_path(archive_key);
    ensure_parent_dir(&path)?;
    let state = json!({
        "schemaVersion": 1,
        "archive": archive_key,
        "descriptor": release_archive_signature(descriptor),
        "targetRoot": display_path(target_root),
        "installedAt": now_ms().to_string()
    });

    fs::write(
        &path,
        format!(
            "{}\n",
            serde_json::to_string_pretty(&state).map_err(|error| error.to_string())?
        ),
    )
    .map_err(|error| {
        io_error(
            "release archive 설치 상태 파일을 쓰지 못했습니다",
            &path,
            error,
        )
    })
}

struct ReleaseArchiveInstallSpec {
    archive_key: &'static str,
    checkpoint_stage: &'static str,
    fallback_name: &'static str,
    download_label: &'static str,
    install_label: &'static str,
    progress: f64,
}

const RELEASE_ARCHIVES: &[ReleaseArchiveInstallSpec] = &[
    ReleaseArchiveInstallSpec {
        archive_key: "mods",
        checkpoint_stage: "mods",
        fallback_name: "Mods.zip",
        download_label: "모드 아카이브",
        install_label: "모드 파일 설치",
        progress: 0.89,
    },
    ReleaseArchiveInstallSpec {
        archive_key: "config",
        checkpoint_stage: "config",
        fallback_name: "config.zip",
        download_label: "설정 아카이브",
        install_label: "모드 설정 설치",
        progress: 0.90,
    },
    ReleaseArchiveInstallSpec {
        archive_key: "shaderpacks",
        checkpoint_stage: "shaders",
        fallback_name: "shaderpacks.zip",
        download_label: "쉐이더 아카이브",
        install_label: "쉐이더 파일 설치",
        progress: 0.91,
    },
];

fn ensure_release_archive_installed(
    app: &tauri::AppHandle,
    data_directory: &Path,
    bundle_root: &Path,
    spec: &ReleaseArchiveInstallSpec,
    descriptor: Option<&Value>,
    force_install: bool,
) -> Result<bool, String> {
    let Some(descriptor) = descriptor.filter(|value| !value.is_null()) else {
        return Ok(false);
    };
    let target_root = release_archive_target_root(bundle_root, spec.archive_key)?;
    let archive_path = release_archive_cache_path(data_directory, descriptor, spec.fallback_name)?;

    if !force_install
        && release_archive_already_installed(
            data_directory,
            &target_root,
            spec.archive_key,
            descriptor,
        )
    {
        remove_file_if_exists(&archive_path)?;
        cleanup_empty_launcher_cache_dirs(data_directory);
        return Ok(false);
    }

    let url = descriptor_string(descriptor, "url")?;
    let file_name = descriptor
        .get("fileName")
        .and_then(Value::as_str)
        .unwrap_or(spec.fallback_name);

    emit_launch_state(app, &format!("{file_name} 다운로드중"), spec.progress);
    ensure_cached_artifact(
        url,
        &archive_path,
        Some(descriptor_required_sha256(descriptor, spec.download_label)?),
        descriptor_optional_size(descriptor, "size"),
        spec.download_label,
    )?;

    emit_launch_state(app, spec.install_label, spec.progress + 0.01);
    let extraction_limits = release_archive_extraction_limits(spec.archive_key)?;
    let root_prefixes = release_archive_root_prefixes(spec.archive_key)?;
    let extraction_result = extract_zip_file_with_limits_and_progress(
        &archive_path,
        &target_root,
        extraction_limits,
        root_prefixes,
        spec.archive_key == "config",
        file_progress_reporter(app, spec.progress + 0.01, spec.progress + 0.03, "설치중"),
    );

    if let Err(error) = extraction_result {
        let _ = remove_path_if_exists(&archive_path);
        return Err(format!(
            "{} 실패: {error} 손상되었거나 안전 제한을 초과한 압축 파일을 삭제했습니다.",
            spec.install_label
        ));
    }

    save_release_archive_state(spec.archive_key, descriptor, &target_root)?;
    remove_file_if_exists(&archive_path)?;
    cleanup_empty_launcher_cache_dirs(data_directory);

    Ok(true)
}

pub(crate) fn ensure_release_archives_synchronized(
    app: &tauri::AppHandle,
    data_directory: &Path,
    bundle_root: &Path,
    channel: &Value,
    reinstall_launcher_content: bool,
    install_checkpoint: &mut Value,
    verification: &FileVerification,
) -> Result<(), String> {
    let manifest = channel.get("modpackManifest");
    if let Some(manifest) = manifest {
        ensure_bundled_required_mods(bundle_root, manifest, verification)?;
    }
    verify_and_sync_archives(bundle_root, manifest, verification, |invalid| {
        let Some(archives) = channel.get("releaseArchives").and_then(Value::as_object) else {
            return Ok(false);
        };
        let mut changed = false;
        for spec in RELEASE_ARCHIVES {
            let key = spec.archive_key;
            let force_install = invalid.contains(&key)
                || (reinstall_launcher_content && matches!(key, "mods" | "shaderpacks"));
            changed |= ensure_release_archive_installed(
                app,
                data_directory,
                bundle_root,
                spec,
                archives.get(key),
                force_install,
            )?;
            mark_install_checkpoint(install_checkpoint, spec.checkpoint_stage)?;
        }
        Ok(changed)
    })
}

fn verify_and_sync_archives(
    bundle_root: &Path,
    manifest: Option<&Value>,
    verification: &FileVerification,
    install: impl FnOnce(&[&str]) -> Result<bool, String>,
) -> Result<(), String> {
    let Some(manifest) = manifest else {
        install(&[])?;
        return Ok(());
    };
    let mut invalid = invalid_release_archive_keys(bundle_root, manifest, verification)?;
    // The profile is locked for this launch. Recheck whenever an archive wrote files.
    if install(&invalid)? {
        verification.forget_under(&bundle_root.join("mods"));
        verification.forget_under(&bundle_root.join("shaderpacks"));
        // An older archive can overwrite a newer embedded JAR at the same path.
        ensure_bundled_required_mods(bundle_root, manifest, verification)?;
        invalid = invalid_release_archive_keys(bundle_root, manifest, verification)?;
    }
    if !invalid.is_empty() {
        return Err(format!(
            "release archive 설치 후 관리 파일 무결성 검증에 실패했습니다: {}",
            invalid.join(", ")
        ));
    }
    Ok(())
}

pub(crate) fn path_is_inside(root: &Path, target: &Path) -> bool {
    let Ok(relative) = target.strip_prefix(root) else {
        return false;
    };

    !relative
        .components()
        .any(|component| matches!(component, std::path::Component::ParentDir))
}

pub(crate) fn managed_file_allowed_root(bundle_root: &Path, kind: &str) -> PathBuf {
    match kind {
        "mod" => bundle_root.join("mods"),
        "shaderpack" => bundle_root.join("shaderpacks"),
        "resourcepack" => bundle_root.join("resourcepacks"),
        "config" | "config-seed" => bundle_root.join("config"),
        _ => bundle_root.to_path_buf(),
    }
}

pub(crate) fn resolve_managed_target_path(
    bundle_root: &Path,
    file_entry: &Value,
) -> Result<PathBuf, String> {
    let relative_path = descriptor_string(file_entry, "path")?;
    let kind = descriptor_string(file_entry, "kind")?;
    let relative = Path::new(relative_path);

    if relative.is_absolute()
        || relative.components().any(|component| {
            matches!(
                component,
                std::path::Component::ParentDir
                    | std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
            )
        })
    {
        return Err(format!(
            "관리 파일 경로가 상대 경로가 아닙니다: {relative_path}"
        ));
    }

    let target_path = bundle_root.join(relative);

    if !path_is_inside(bundle_root, &target_path) {
        return Err(format!(
            "관리 파일 경로가 번들 루트 밖으로 나갑니다: {relative_path}"
        ));
    }

    let allowed_root = managed_file_allowed_root(bundle_root, kind);

    if !path_is_inside(&allowed_root, &target_path) {
        return Err(format!(
            "관리 파일 경로가 허용된 {kind} 루트 밖입니다: {relative_path}"
        ));
    }

    Ok(target_path)
}

pub(crate) fn invalid_release_archive_keys(
    bundle_root: &Path,
    modpack_manifest: &Value,
    verification: &FileVerification,
) -> Result<Vec<&'static str>, String> {
    let files = modpack_manifest
        .get("files")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let invalid = verify_files_in_parallel(files, |file_entry| {
        let kind = descriptor_string(file_entry, "kind")?;
        let archive_key = match kind {
            "mod" => "mods",
            "shaderpack" => "shaderpacks",
            "config" | "config-seed" | "resourcepack" => return Ok(None),
            _ => return Err(format!("지원하지 않는 관리 파일 kind입니다: {kind}")),
        };
        let active_path = resolve_managed_target_path(bundle_root, file_entry)?;
        if verification.matches_verified_file(bundle_root, &active_path, file_entry)
            || (kind == "mod"
                && verification.matches_verified_file(
                    bundle_root,
                    &disabled_mod_path(&active_path),
                    file_entry,
                ))
        {
            return Ok(None);
        }
        let target_path = installed_managed_file_path(bundle_root, file_entry)?;
        let is_valid = verification
            .check(bundle_root, &target_path, file_entry)
            .is_ok();
        Ok((!is_valid).then_some(archive_key))
    })?;

    let mut result: Vec<_> = invalid.into_iter().flatten().collect();
    result.sort_unstable();
    result.dedup();
    Ok(result)
}

pub(crate) fn copy_cache_file_to_target(
    cache_path: &Path,
    target_path: &Path,
) -> Result<(), String> {
    ensure_parent_dir(target_path)?;
    let temp_path = target_path.with_extension(format!("tmp-{}", now_ms()));
    remove_path_if_exists(&temp_path)?;
    fs::copy(cache_path, &temp_path).map_err(|error| error.to_string())?;
    remove_path_if_exists(target_path)?;
    fs::rename(temp_path, target_path).map_err(|error| error.to_string())
}

pub(crate) fn ensure_managed_file_installed(
    data_directory: &Path,
    bundle_root: &Path,
    file_entry: &Value,
    seed_only: bool,
    verification: &FileVerification,
) -> Result<bool, String> {
    let target_path = installed_managed_file_path(bundle_root, file_entry)?;

    if seed_only && target_path.exists() {
        return Ok(false);
    }

    let expected_size = descriptor_size(file_entry, "size")?;
    let expected_sha256 = descriptor_string(file_entry, "sha256")?;

    ensure_safe_profile_path(bundle_root, &target_path)?;
    if verification
        .check(bundle_root, &target_path, file_entry)
        .is_ok()
    {
        return Ok(false);
    }

    let cache_path = modpack_file_cache_path(data_directory, file_entry);
    ensure_cached_artifact(
        descriptor_string(file_entry, "url")?,
        &cache_path,
        Some(expected_sha256),
        Some(expected_size),
        descriptor_string(file_entry, "path")?,
    )?;
    copy_cache_file_to_target(&cache_path, &target_path)?;
    verification.check(bundle_root, &target_path, file_entry)?;

    Ok(true)
}

pub(crate) fn ensure_modpack_synchronized(
    app: &tauri::AppHandle,
    data_directory: &Path,
    bundle_root: &Path,
    server_manifest: &Value,
    launch_plan: Option<&Value>,
    descriptor: Option<&Value>,
    verification: &FileVerification,
) -> Result<(Option<Value>, Option<PathBuf>, usize), String> {
    let Some(descriptor) = descriptor.filter(|value| !value.is_null()) else {
        return Ok((None, None, 0));
    };
    let launch_plan = launch_plan
        .ok_or_else(|| "modpack 동기화에는 launch-profile.json이 필요합니다.".to_string())?;
    let embedded_manifest = descriptor.get("files").and_then(Value::as_array).is_some();

    let (modpack_manifest, manifest_path) = if embedded_manifest {
        (descriptor.clone(), None)
    } else {
        let manifest_cache_path = modpack_manifest_cache_path(data_directory, descriptor);
        emit_launch_state(app, "모드 구성 확인", 0.89);
        ensure_cached_artifact(
            descriptor_string(descriptor, "url")?,
            &manifest_cache_path,
            Some(descriptor_string(descriptor, "sha256")?),
            Some(descriptor_size(descriptor, "size")?),
            "Modpack manifest",
        )?;

        (
            read_json_file(&manifest_cache_path)?,
            Some(manifest_cache_path),
        )
    };

    validate_modpack_manifest(&modpack_manifest, !embedded_manifest)?;
    assert_compatible_modpack(server_manifest, launch_plan, descriptor, &modpack_manifest)?;

    let mut changed_count = 0;
    if !embedded_manifest {
        let files = modpack_manifest
            .get("files")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);

        emit_launch_state(app, "모드 파일 다운로드", 0.90);
        for file_entry in files {
            let kind = descriptor_string(file_entry, "kind")?;
            let seed_only = matches!(kind, "config" | "config-seed");

            if ensure_managed_file_installed(
                data_directory,
                bundle_root,
                file_entry,
                seed_only,
                verification,
            )? {
                changed_count += 1;
            }
        }
    }

    emit_launch_state(app, "모드 구성 정리", 0.93);
    if reconcile_installed_mods(bundle_root, &modpack_manifest)? {
        verification.forget_under(&bundle_root.join("mods"));
        let invalid = invalid_release_archive_keys(bundle_root, &modpack_manifest, verification)?;
        if !invalid.is_empty() {
            return Err(format!(
                "모드 구성 적용 후 관리 파일 무결성 검증에 실패했습니다: {}",
                invalid.join(", ")
            ));
        }
    }

    Ok((Some(modpack_manifest), manifest_path, changed_count))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_sync_detects_same_size_damage_and_checks_newly_installed_bytes() {
        let root = std::env::temp_dir().join(format!(
            "egoverse-archive-check-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let path = root.join("mods/test.jar");
        ensure_parent_dir(&path).unwrap();
        fs::write(&path, b"valid").unwrap();
        let manifest = json!({"files": [{
            "kind": "mod", "path": "mods/test.jar", "size": 5, "sha256": sha256_file(&path).unwrap()
        }]});

        verify_and_sync_archives(
            &root,
            Some(&manifest),
            &FileVerification::default(),
            |invalid| {
                assert!(invalid.is_empty());
                Ok(false)
            },
        )
        .unwrap();
        fs::write(&path, b"wrong").unwrap();
        assert!(verify_and_sync_archives(
            &root,
            Some(&manifest),
            &FileVerification::default(),
            |invalid| {
                assert_eq!(invalid, ["mods"]);
                Ok(false)
            }
        )
        .is_err());
        verify_and_sync_archives(
            &root,
            Some(&manifest),
            &FileVerification::default(),
            |invalid| {
                assert_eq!(invalid, ["mods"]);
                fs::write(&path, b"valid").unwrap();
                Ok(true)
            },
        )
        .unwrap();
        assert!(verify_and_sync_archives(
            &root,
            Some(&manifest),
            &FileVerification::default(),
            |invalid| {
                assert!(invalid.is_empty());
                fs::write(&path, b"wrong").unwrap();
                Ok(true)
            }
        )
        .is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
