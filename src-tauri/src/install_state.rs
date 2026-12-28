use crate::*;

pub(crate) const MINECRAFT_INSTALL_STAGES: [&str; 5] = [
    "minecraft-1-metadata",
    "minecraft-2-libraries",
    "minecraft-3-fabric",
    "minecraft-4-client",
    "minecraft-5-assets",
];

pub(crate) fn migrate_legacy_install_state(data_directory: &Path) -> Result<(), String> {
    let path = launcher_install_state_path();
    let legacy_path = legacy_install_state_path(data_directory);
    ensure_local_path(&legacy_path)?;
    ensure_local_path(&path)?;

    if path.exists() || !legacy_path.exists() {
        return Ok(());
    }

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| io_error("설치 상태 상위 폴더를 만들지 못했습니다", parent, error))?;
    }

    fs::rename(&legacy_path, &path).map_err(|error| {
        contextual_error(
            &format!(
                "설치 상태 파일을 런처 루트로 이동하지 못했습니다 (from: {}, to: {})",
                display_path(&legacy_path),
                display_path(&path)
            ),
            error,
        )
    })?;

    let _ = fs::remove_dir(data_directory.join("state"));
    Ok(())
}

pub(crate) fn state_temp_path(path: &Path) -> PathBuf {
    path.with_extension("json.tmp")
}

pub(crate) fn state_backup_path(path: &Path) -> PathBuf {
    path.with_extension("json.bak")
}

pub(crate) fn recover_json_state_file(path: &Path) -> Result<(), String> {
    ensure_local_path(path)?;
    ensure_local_path(&state_temp_path(path))?;
    ensure_local_path(&state_backup_path(path))?;
    ensure_parent_dir(path)?;
    let temp_path = state_temp_path(path);
    let backup_path = state_backup_path(path);

    if temp_path.exists() {
        if read_json_file(&temp_path).is_ok() {
            if path.is_dir() {
                return Err("상태 파일 위치에 폴더가 있습니다.".into());
            }
            fs::rename(&temp_path, path).map_err(|error| {
                contextual_error(
                    &format!(
                        "상태 임시 파일 복구에 실패했습니다 (from: {}, to: {})",
                        display_path(&temp_path),
                        display_path(path)
                    ),
                    error,
                )
            })?;
            remove_file_if_exists(&backup_path)?;
            return Ok(());
        }

        remove_file_if_exists(&temp_path)?;
    }

    if !path.exists() && backup_path.exists() {
        fs::rename(&backup_path, path).map_err(|error| {
            contextual_error(
                &format!(
                    "상태 백업 파일 복구에 실패했습니다 (from: {}, to: {})",
                    display_path(&backup_path),
                    display_path(path)
                ),
                error,
            )
        })?;
        return Ok(());
    }

    if path.exists() {
        remove_file_if_exists(&backup_path)?;
    }

    Ok(())
}

pub(crate) fn load_install_state(data_directory: &Path) -> Result<Option<Value>, String> {
    migrate_legacy_install_state(data_directory)?;
    let path = launcher_install_state_path();
    recover_json_state_file(&path)?;

    if !path.exists() {
        return Ok(None);
    }

    read_json_file(&path).map(Some)
}

pub(crate) fn write_json_state_atomic(
    path: &Path,
    state: &Value,
    label: &str,
) -> Result<(), String> {
    recover_json_state_file(path)?;
    let content = format!(
        "{}\n",
        serde_json::to_string_pretty(state).map_err(|error| error.to_string())?
    );
    write_config_file_atomically(path, &content)
        .map_err(|error| contextual_error(&format!("{label} 저장 실패"), error))
}

pub(crate) fn save_install_state(data_directory: &Path, state: &Value) -> Result<(), String> {
    migrate_legacy_install_state(data_directory)?;
    write_json_state_atomic(&launcher_install_state_path(), state, "설치 상태")
}

pub(crate) fn launcher_install_checkpoint_path() -> PathBuf {
    storage_root_path().join("install-checkpoint.json")
}

pub(crate) fn load_or_create_install_checkpoint(identity: &Value) -> Result<(Value, bool), String> {
    let path = launcher_install_checkpoint_path();
    recover_json_state_file(&path)?;
    let existing = if path.exists() {
        read_json_file(&path).ok()
    } else {
        None
    };

    if let Some(checkpoint) = existing {
        let matches_identity = checkpoint.get("schemaVersion").and_then(Value::as_u64) == Some(1)
            && checkpoint.get("identity") == Some(identity);

        if matches_identity {
            return Ok((checkpoint, false));
        }
    }

    let checkpoint = json!({
        "schemaVersion": 1,
        "identity": identity,
        "completedStages": [],
        "updatedAt": now_ms().to_string()
    });
    write_json_state_atomic(&path, &checkpoint, "설치 체크포인트")?;
    Ok((checkpoint, true))
}

pub(crate) fn install_checkpoint_completed(checkpoint: &Value, stage: &str) -> bool {
    checkpoint
        .get("completedStages")
        .and_then(Value::as_array)
        .is_some_and(|stages| stages.iter().any(|value| value.as_str() == Some(stage)))
}

pub(crate) fn mark_install_checkpoint(checkpoint: &mut Value, stage: &str) -> Result<(), String> {
    mark_install_checkpoint_at(&launcher_install_checkpoint_path(), checkpoint, stage)
}

fn mark_install_checkpoint_at(
    path: &Path,
    checkpoint: &mut Value,
    stage: &str,
) -> Result<(), String> {
    if install_checkpoint_completed(checkpoint, stage) {
        return Ok(());
    }
    let mut updated = checkpoint.clone();
    let object = updated
        .as_object_mut()
        .ok_or_else(|| "설치 체크포인트 형식이 올바르지 않습니다.".to_string())?;
    let completed_stages = object
        .entry("completedStages".to_string())
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .ok_or_else(|| "설치 체크포인트 completedStages 형식이 올바르지 않습니다.".to_string())?;

    completed_stages.push(Value::String(stage.to_string()));
    object.insert("updatedAt".to_string(), Value::String(now_ms().to_string()));
    write_json_state_atomic(path, &updated, "설치 체크포인트")?;
    *checkpoint = updated;
    Ok(())
}

#[cfg(test)]
mod install_checkpoint_tests {
    use super::*;

    #[test]
    fn completed_checkpoints_skip_writes_and_failed_saves_can_be_retried() {
        let root = std::env::temp_dir().join(format!(
            "egoverse-checkpoint-write-{}-{}",
            std::process::id(),
            now_ms()
        ));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("checkpoint.json");
        let mut checkpoint = json!({"completedStages": [], "updatedAt": "old"});
        let original = checkpoint.clone();
        fs::write(&path, b"blocked parent").unwrap();
        assert!(
            mark_install_checkpoint_at(&path.join("child"), &mut checkpoint, "runtime").is_err()
        );
        assert_eq!(checkpoint, original);
        fs::remove_file(&path).unwrap();
        mark_install_checkpoint_at(&path, &mut checkpoint, "runtime").unwrap();
        assert_eq!(read_json_file(&path).unwrap(), checkpoint);

        let file = File::options().write(true).open(&path).unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(60))
            .unwrap();
        let modified = file.metadata().unwrap().modified().unwrap();
        drop(file);
        mark_install_checkpoint_at(&path, &mut checkpoint, "runtime").unwrap();
        assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), modified);
        assert_eq!(checkpoint["completedStages"], json!(["runtime"]));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    pub(crate) fn minecraft_install_has_five_ordered_stages() {
        assert_eq!(MINECRAFT_INSTALL_STAGES.len(), 5);
        assert_eq!(MINECRAFT_INSTALL_STAGES[0], "minecraft-1-metadata");
        assert_eq!(MINECRAFT_INSTALL_STAGES[4], "minecraft-5-assets");
    }

    #[test]
    pub(crate) fn completed_stage_lookup_is_exact() {
        let checkpoint = json!({
            "completedStages": ["runtime", "minecraft-1-metadata"]
        });

        assert!(install_checkpoint_completed(&checkpoint, "runtime"));
        assert!(install_checkpoint_completed(
            &checkpoint,
            "minecraft-1-metadata"
        ));
        assert!(!install_checkpoint_completed(
            &checkpoint,
            "minecraft-2-libraries"
        ));
    }

    #[test]
    fn failed_state_replacement_keeps_the_original_and_never_removes_directories() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("state.json");
        let first = json!({"value": 1});
        let second = json!({"value": 2});
        write_json_state_atomic(&path, &first, "test").unwrap();
        let locked = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        assert!(write_json_state_atomic(&path, &second, "test").is_err());
        drop(locked);
        assert_eq!(read_json_file(&path).unwrap(), first);
        write_json_state_atomic(&path, &second, "test").unwrap();
        assert_eq!(read_json_file(&path).unwrap(), second);
        let temporary = state_temp_path(&path);
        fs::create_dir(&temporary).unwrap();
        fs::write(temporary.join("keep"), b"keep").unwrap();
        assert!(write_json_state_atomic(&path, &first, "test").is_err());
        assert!(temporary.join("keep").exists());
        assert_eq!(read_json_file(&path).unwrap(), second);
    }

    #[test]
    pub(crate) fn recovers_a_synced_temporary_state_file() {
        let directory = std::env::temp_dir().join(format!(
            "egoverse-checkpoint-test-{}-{}",
            std::process::id(),
            now_ms()
        ));
        fs::create_dir_all(&directory).expect("test directory should be created");
        let path = directory.join("state.json");
        fs::write(&path, "{\"value\":1}\n").expect("old state should be written");
        fs::write(state_temp_path(&path), "{\"value\":2}\n")
            .expect("temporary state should be written");

        recover_json_state_file(&path).expect("temporary state should be recovered");
        let recovered = read_json_file(&path).expect("recovered state should be valid");
        assert_eq!(recovered.get("value").and_then(Value::as_u64), Some(2));

        fs::remove_dir_all(directory).expect("test directory should be removed");
    }
}
