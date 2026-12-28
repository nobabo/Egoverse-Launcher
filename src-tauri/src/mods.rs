use crate::*;
use serde::Deserialize;
use std::collections::HashMap;

const MOD_STATE_FILE: &str = "launcher-mods.json";
const MAX_MOD_METADATA_BYTES: u64 = 1024 * 1024;
include!(concat!(env!("OUT_DIR"), "/bundled_mods.rs"));

#[derive(Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct ModState {
    disabled: HashSet<String>,
    managed_files: Vec<Value>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InstalledMod {
    file_name: String,
    name: String,
    version: Option<String>,
    enabled: bool,
    required: bool,
    managed: bool,
    authors: Vec<String>,
    icon: Option<String>,
    project_url: Option<String>,
    dependents: Vec<String>,
    #[serde(skip)]
    links: Arc<ModLinks>,
}

/// Mod IDs a JAR provides and requires, including the JARs nested inside it.
#[derive(Default)]
struct ModLinks {
    ids: Vec<String>,
    depends: Vec<String>,
    nested: Vec<ModLinks>,
}

fn mod_path_key(path: &Path, bundle_root: &Path) -> String {
    path.strip_prefix(bundle_root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase()
}

pub(crate) fn disabled_mod_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".disabled");
    PathBuf::from(name)
}

fn mod_target_path(bundle_root: &Path, file_name: &str) -> Result<PathBuf, String> {
    if !file_name.to_ascii_lowercase().ends_with(".jar")
        || file_name.split('/').any(|part| {
            part.is_empty()
                || matches!(part, "." | "..")
                || part.ends_with(['.', ' '])
                || part
                    .chars()
                    .any(|c| c.is_control() || "\\:<>\"|?*".contains(c))
        })
    {
        return Err("올바른 모드 JAR 파일명이 아닙니다.".to_string());
    }
    let path = resolve_managed_target_path(
        bundle_root,
        &json!({ "kind": "mod", "path": format!("mods/{file_name}") }),
    )?;
    ensure_safe_profile_path(bundle_root, &path)?;
    ensure_safe_profile_path(bundle_root, &disabled_mod_path(&path))?;
    Ok(path)
}

fn ensure_mod_state_paths(root: &Path) -> Result<PathBuf, String> {
    let path = root.join(MOD_STATE_FILE);
    for candidate in [&path, &state_temp_path(&path), &state_backup_path(&path)] {
        ensure_safe_profile_path(root, candidate)?;
    }
    Ok(path)
}

fn load_mod_state(root: &Path) -> Result<ModState, String> {
    let path = ensure_mod_state_paths(root)?;
    recover_json_state_file(&path)?;
    if !path.exists() {
        return Ok(ModState::default());
    }
    serde_json::from_value(read_json_file(&path)?)
        .map_err(|error| format!("모드 상태를 읽지 못했습니다: {error}"))
}

fn save_mod_state(root: &Path, state: &ModState) -> Result<(), String> {
    let path = ensure_mod_state_paths(root)?;
    write_json_state_atomic(&path, &json!(state), "모드 상태")
}

pub(crate) fn mod_is_required(file_entry: &Value) -> bool {
    // Missing or invalid policy must never unlock a managed mod.
    file_entry.get("required").and_then(Value::as_bool) != Some(false)
}

fn mod_entries(manifest: &Value) -> impl Iterator<Item = &Value> {
    manifest
        .get("files")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|entry| entry.get("kind").and_then(Value::as_str) == Some("mod"))
}

fn managed_mod_entry<'a>(manifest: &'a Value, key: &str) -> Option<&'a Value> {
    mod_entries(manifest).find(|entry| {
        entry
            .get("path")
            .and_then(Value::as_str)
            .is_some_and(|path| path.eq_ignore_ascii_case(key))
    })
}

pub(crate) fn installed_managed_file_path(
    bundle_root: &Path,
    file_entry: &Value,
) -> Result<PathBuf, String> {
    let path = resolve_managed_target_path(bundle_root, file_entry)?;
    if file_entry.get("kind").and_then(Value::as_str) == Some("mod") {
        ensure_safe_profile_path(bundle_root, &path)?;
        let disabled = disabled_mod_path(&path);
        ensure_safe_profile_path(bundle_root, &disabled)?;
        if !path.exists() && disabled.exists() {
            return Ok(disabled);
        }
    }
    Ok(path)
}

fn read_mod_metadata(path: &Path) -> Option<Value> {
    let mut archive = zip::ZipArchive::new(File::open(path).ok()?).ok()?;
    read_fabric_metadata(&mut archive)
}

pub(crate) fn read_fabric_metadata<R: Read + io::Seek>(
    archive: &mut zip::ZipArchive<R>,
) -> Option<Value> {
    let entry = archive.by_name("fabric.mod.json").ok()?;
    if entry.size() > MAX_MOD_METADATA_BYTES {
        return None;
    }
    let mut bytes = Vec::new();
    entry
        .take(MAX_MOD_METADATA_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_MOD_METADATA_BYTES {
        return None;
    }
    parse_mod_metadata(&bytes)
}

// Share both limits across all descendants of a single mod, including siblings.
struct JarBudget {
    files: usize,
    bytes: u64,
}

fn read_mod_links<R: Read + io::Seek>(
    reader: R,
    depth: usize,
    budget: &mut JarBudget,
) -> Option<ModLinks> {
    const MAX_DEPTH: usize = 4;
    const MAX_NESTED_BYTES: u64 = 32 * 1024 * 1024;
    let mut archive = zip::ZipArchive::new(reader).ok()?;
    if archive.len() > 65_536 {
        return None;
    }
    let metadata = read_fabric_metadata(&mut archive)?;
    let array = |key: &str| metadata[key].as_array().into_iter().flatten();
    let mut links = ModLinks {
        ids: metadata["id"]
            .as_str()
            .into_iter()
            .chain(array("provides").filter_map(Value::as_str))
            .map(str::to_string)
            .collect(),
        depends: metadata["depends"]
            .as_object()
            .into_iter()
            .flat_map(|depends| depends.keys().cloned())
            .collect(),
        nested: Vec::new(),
    };
    if depth < MAX_DEPTH {
        let mut seen = HashSet::new();
        for file in array("jars").filter_map(|jar| jar["file"].as_str()) {
            if budget.files == 0 || budget.bytes == 0 {
                break;
            }
            if !seen.insert(file) {
                continue;
            }
            budget.files -= 1;
            let Ok(entry) = archive.by_name(file) else {
                continue;
            };
            let size = entry.size();
            if size == 0 || size > MAX_NESTED_BYTES || size > budget.bytes {
                continue;
            }
            budget.bytes -= size;
            let mut bytes = Vec::new();
            if entry.take(size + 1).read_to_end(&mut bytes).is_err() || bytes.len() as u64 != size {
                continue;
            }
            links
                .nested
                .extend(read_mod_links(io::Cursor::new(bytes), depth + 1, budget));
        }
    }
    Some(links)
}

/// The list reloads whenever the window regains focus, so unchanged JARs are not read again.
fn cached_mod_links(path: &Path, metadata: &fs::Metadata) -> Arc<ModLinks> {
    type Cache = HashMap<PathBuf, (u64, Option<SystemTime>, Arc<ModLinks>)>;
    static CACHE: Mutex<Option<Cache>> = Mutex::new(None);
    let (size, modified) = (metadata.len(), metadata.modified().ok());
    let mut cache = CACHE.lock().unwrap_or_else(|error| error.into_inner());
    let cache = cache.get_or_insert_with(HashMap::new);
    if let Some((_, _, links)) = cache.get(path).filter(|(cached_size, cached_modified, _)| {
        *cached_size == size && modified.is_some() && *cached_modified == modified
    }) {
        return links.clone();
    }
    let links = Arc::new(
        File::open(path)
            .ok()
            .and_then(|file| {
                read_mod_links(
                    file,
                    0,
                    &mut JarBudget {
                        files: 128,
                        bytes: 128 * 1024 * 1024,
                    },
                )
            })
            .unwrap_or_default(),
    );
    cache.insert(path.to_path_buf(), (size, modified, links.clone()));
    links
}

struct ModNode<'a> {
    owner: usize,
    parent: Option<usize>,
    links: &'a ModLinks,
}

fn push_mod_nodes<'a>(
    nodes: &mut Vec<ModNode<'a>>,
    owner: usize,
    parent: Option<usize>,
    links: &'a ModLinks,
) {
    let index = nodes.len();
    nodes.push(ModNode {
        owner,
        parent,
        links,
    });
    for nested in &links.nested {
        push_mod_nodes(nodes, owner, Some(index), nested);
    }
}

/// Which nodes can still load without `excluded`. IDs that no installed mod provides, such as
/// `minecraft`, are ignored because turning a mod off cannot affect them.
fn loadable_mods(nodes: &[ModNode], known: &HashSet<&str>, excluded: Option<usize>) -> Vec<bool> {
    let mut alive: Vec<_> = nodes
        .iter()
        .map(|node| Some(node.owner) != excluded)
        .collect();
    loop {
        let provided: HashSet<_> = nodes
            .iter()
            .zip(&alive)
            .filter(|(_, alive)| **alive)
            .flat_map(|(node, _)| node.links.ids.iter().map(String::as_str))
            .collect();
        let next: Vec<_> =
            nodes
                .iter()
                .zip(&alive)
                .map(|(node, was_alive)| {
                    *was_alive
                        && node.parent.is_none_or(|parent| alive[parent])
                        && node.links.depends.iter().all(|id| {
                            !known.contains(id.as_str()) || provided.contains(id.as_str())
                        })
                })
                .collect();
        if next == alive {
            return alive;
        }
        alive = next;
    }
}

/// Fabric Loader ships this itself, so a copy nested in another mod is never the one that matters.
const LOADER_PROVIDED_ID: &str = "mixinextras";

/// Names the enabled mods that stop working, directly or through another mod, once each mod is off.
fn mod_dependents(mods: &[InstalledMod]) -> Vec<Vec<String>> {
    let mut nodes = Vec::new();
    for (owner, item) in mods.iter().enumerate().filter(|(_, item)| item.enabled) {
        push_mod_nodes(&mut nodes, owner, None, &item.links);
    }
    let known = nodes
        .iter()
        .flat_map(|node| node.links.ids.iter().map(String::as_str))
        .filter(|id| *id != LOADER_PROVIDED_ID)
        .collect();
    let before = loadable_mods(&nodes, &known, None);
    mods.iter()
        .enumerate()
        .map(|(index, item)| {
            if !item.enabled || item.required {
                return Vec::new();
            }
            let after = loadable_mods(&nodes, &known, Some(index));
            nodes
                .iter()
                .enumerate()
                .filter(|(at, node)| {
                    node.parent.is_none() && node.owner != index && before[*at] && !after[*at]
                })
                .map(|(_, node)| mods[node.owner].name.clone())
                .collect()
        })
        .collect()
}

fn parse_mod_metadata(bytes: &[u8]) -> Option<Value> {
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
    if let Ok(value) = serde_json::from_slice(bytes) {
        return Some(value);
    }
    // Fabric accepts literal newlines in quoted descriptions. Normalize those
    // controls without changing authors, icon paths or other metadata values.
    let mut normalized = Vec::with_capacity(bytes.len());
    let (mut quoted, mut escaped) = (false, false);
    for &byte in bytes {
        if quoted && !escaped && byte < 0x20 {
            normalized.extend_from_slice(format!("\\u{byte:04x}").as_bytes());
            continue;
        }
        normalized.push(byte);
        if escaped {
            escaped = false;
        } else if quoted && byte == b'\\' {
            escaped = true;
        } else if byte == b'"' {
            quoted = !quoted;
        }
    }
    serde_json::from_slice(&normalized).ok()
}

fn metadata_text(metadata: Option<&Value>, key: &str) -> Option<String> {
    metadata?
        .get(key)?
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(|text| text.chars().take(256).collect())
}

fn mod_authors(metadata: Option<&Value>) -> Vec<String> {
    metadata
        .and_then(|value| value.get("authors"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(16)
        .filter_map(|author| {
            author
                .as_str()
                .or_else(|| author.get("name").and_then(Value::as_str))
        })
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(|name| name.chars().take(128).collect())
        .collect()
}

fn mod_icon(path: &Path, metadata: Option<&Value>) -> Option<String> {
    const LIMIT: u64 = 512 * 1024;
    let icon = metadata?.get("icon")?;
    let name = icon.as_str().or_else(|| {
        icon.as_object()?
            .iter()
            .filter_map(|(size, path)| Some((size.parse::<u32>().ok()?, path.as_str()?)))
            .min_by_key(|(size, _)| size.abs_diff(64))
            .map(|(_, path)| path)
    })?;
    if name.starts_with('/') || name.contains('\\') || name.split('/').any(|part| part == "..") {
        return None;
    }
    let mut archive = zip::ZipArchive::new(File::open(path).ok()?).ok()?;
    let entry = archive.by_name(name).ok()?;
    if entry.size() > LIMIT {
        return None;
    }
    let mut bytes = Vec::new();
    entry.take(LIMIT + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > LIMIT {
        return None;
    }
    image_data_url(&bytes)
}

fn image_data_url(bytes: &[u8]) -> Option<String> {
    if bytes.len() > 512 * 1024 {
        return None;
    }
    let mime = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        "image/jpeg"
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        "image/gif"
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        "image/webp"
    } else {
        return None;
    };
    Some(format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}

fn mod_project_url(entry: Option<&Value>, metadata: Option<&Value>) -> Option<String> {
    let candidates = [
        entry
            .and_then(|entry| entry.get("projectUrl"))
            .and_then(Value::as_str),
        metadata
            .and_then(|metadata| metadata.pointer("/contact/homepage"))
            .and_then(Value::as_str),
        metadata
            .and_then(|metadata| metadata.pointer("/contact/sources"))
            .and_then(Value::as_str),
    ];
    candidates.into_iter().flatten().find_map(|value| {
        let url = Url::parse(value).ok()?;
        (url.scheme() == "https"
            && url.username().is_empty()
            && url.password().is_none()
            && url.port_or_known_default() == Some(443)
            && is_trusted_browser_host(&url))
        .then(|| url.to_string())
    })
}

fn scan_mods(
    root: &Path,
    directory: &Path,
    manifest: &Value,
    mods: &mut Vec<InstalledMod>,
) -> Result<(), String> {
    ensure_safe_profile_path(root, directory)?;
    if directory
        .strip_prefix(root)
        .is_ok_and(|path| path.components().count() > 16)
    {
        return Err("모드 폴더가 너무 깊게 중첩되어 있습니다.".into());
    }
    if !directory.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(directory)
        .map_err(|error| io_error("모드 폴더를 읽지 못했습니다", directory, error))?
    {
        let entry = entry.map_err(|error| error.to_string())?;
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path).map_err(|error| error.to_string())?;
        if is_profile_link(&metadata) {
            continue;
        }
        if metadata.is_dir() {
            scan_mods(root, &path, manifest, mods)?;
            continue;
        }
        if !metadata.is_file() {
            continue;
        }
        let relative = path
            .strip_prefix(root.join("mods"))
            .map_err(|error| error.to_string())?;
        let raw_name = relative.to_string_lossy().replace('\\', "/");
        let enabled = !raw_name.to_ascii_lowercase().ends_with(".jar.disabled");
        let file_name = if enabled {
            raw_name
        } else {
            raw_name[..raw_name.len() - ".disabled".len()].to_string()
        };
        if !file_name.to_ascii_lowercase().ends_with(".jar") {
            continue;
        }
        mod_target_path(root, &file_name)?;
        if mods.len() >= 2048 {
            return Err("한 번에 확인할 수 있는 모드 수를 초과했습니다.".into());
        }
        let key = format!("mods/{file_name}").to_ascii_lowercase();
        let managed = managed_mod_entry(manifest, &key);
        let links = cached_mod_links(&path, &metadata);
        let metadata = read_mod_metadata(&path);
        let display = metadata_text(metadata.as_ref(), "id")
            .and_then(|id| {
                BUNDLED_MOD_DISPLAY
                    .iter()
                    .find(|(target, _, _)| *target == id)
            })
            .and_then(|(_, info, icon)| Some((serde_json::from_str::<Value>(info).ok()?, *icon)));
        mods.push(InstalledMod {
            name: metadata_text(metadata.as_ref(), "name")
                .or_else(|| metadata_text(managed, "title"))
                .unwrap_or_else(|| file_name.clone()),
            version: metadata_text(metadata.as_ref(), "version"),
            file_name,
            enabled,
            required: managed.is_some_and(mod_is_required),
            managed: managed.is_some(),
            authors: mod_authors(display.as_ref().map(|(info, _)| info).or(metadata.as_ref())),
            icon: display
                .as_ref()
                .and_then(|(_, bytes)| image_data_url(bytes))
                .or_else(|| mod_icon(&path, metadata.as_ref())),
            project_url: mod_project_url(managed, metadata.as_ref()),
            dependents: Vec::new(),
            links,
        });
    }
    Ok(())
}

pub(crate) fn installed_mods_catalog(
    root: &Path,
    manifest: &Value,
    can_modify: bool,
) -> Result<Value, String> {
    let mut mods = Vec::new();
    scan_mods(root, &root.join("mods"), manifest, &mut mods)?;
    mods.sort_by(|a, b| {
        b.required
            .cmp(&a.required)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.file_name.cmp(&b.file_name))
    });
    let dependents = mod_dependents(&mods);
    for (item, names) in mods.iter_mut().zip(dependents) {
        item.dependents = names;
    }
    Ok(json!({ "mods": mods, "canModify": can_modify }))
}

pub(crate) fn set_installed_mod_enabled(
    root: &Path,
    manifest: &Value,
    file_name: &str,
    enabled: bool,
) -> Result<(), String> {
    let path = mod_target_path(root, file_name)?;
    let key = mod_path_key(&path, root);
    if !enabled && managed_mod_entry(manifest, &key).is_some_and(mod_is_required) {
        return Err("관리자가 지정한 필수 모드는 비활성화할 수 없습니다.".to_string());
    }
    let disabled = disabled_mod_path(&path);
    let (source, target) = if enabled {
        (&disabled, &path)
    } else {
        (&path, &disabled)
    };
    if target.exists() {
        return Err("같은 모드의 활성·비활성 파일이 겹칩니다. 폴더에서 중복 파일을 확인하고 새로고침해 주세요.".to_string());
    }
    if !fs::metadata(source).is_ok_and(|metadata| metadata.is_file()) {
        return Err("모드 파일을 찾지 못했습니다. 목록을 새로고침해 주세요.".to_string());
    }
    let mut state = load_mod_state(root)?;
    if enabled {
        state.disabled.remove(&key);
    } else {
        state.disabled.insert(key);
    }
    fs::rename(source, target)
        .map_err(|error| io_error("모드 상태를 변경하지 못했습니다", source, error))?;
    if let Err(error) = save_mod_state(root, &state) {
        let rollback = fs::rename(target, source);
        return Err(match rollback {
            Ok(()) => error,
            Err(rollback_error) => format!("{error}\n모드 파일 복구 실패: {rollback_error}"),
        });
    }
    Ok(())
}

pub(crate) fn acquire_mod_change_permit<'a>(
    pending: &'a AtomicBool,
    launch_pending: &AtomicBool,
    game_process_id: &AtomicU32,
) -> Result<LaunchPermit<'a>, String> {
    let permit = LaunchPermit::acquire(pending)
        .ok_or_else(|| "게임 준비 또는 다른 모드 변경이 진행 중입니다.".to_string())?;
    if launch_pending.load(Ordering::SeqCst) {
        return Err("게임 준비 중에는 모드를 변경할 수 없습니다.".to_string());
    }
    if game_process_id.load(Ordering::SeqCst) != 0 {
        return Err("게임 실행 중에는 모드를 변경할 수 없습니다.".to_string());
    }
    Ok(permit)
}

pub(crate) fn load_mod_policy() -> Result<Value, String> {
    let distribution = read_cached_distribution_manifest()
        .or_else(|_| read_distribution_manifest().map(|manifests| manifests.selected))?;
    let distribution = apply_bundled_mod_policy(&distribution)?;
    let user_config = load_or_create_user_config()?;
    let app_config = load_app_config()?;
    let (_, channel) = selected_distribution_channel(&distribution, &user_config, &app_config)?;
    let manifest = channel
        .get("modpackManifest")
        .ok_or_else(|| "서명된 배포 목록에 모드 정책이 없습니다.".to_string())?;
    // All currently supported signed distributions embed their mod inventory.
    validate_modpack_manifest(manifest, false)?;
    Ok(manifest.clone())
}

fn bundled_artifact(entry: &Value) -> Option<&'static [u8]> {
    let path = entry.get("path")?.as_str()?;
    let (_, bytes) = BUNDLED_MOD_ARTIFACTS
        .iter()
        .find(|(target, _)| target.eq_ignore_ascii_case(path))?;
    let hash = format!("{:x}", Sha256::digest(bytes));
    (entry.get("size").and_then(Value::as_u64) == Some(bytes.len() as u64)
        && entry.get("sha256").and_then(Value::as_str) == Some(hash.as_str()))
    .then_some(*bytes)
}

pub(crate) fn apply_bundled_mod_policy(distribution: &Value) -> Result<Value, String> {
    let bundled = read_bundled_distribution_manifest()?;
    merge_mod_policy(distribution, &bundled)
}

// Downloads keep the signed release URLs and hashes. Debug builds also test newer
// signed, embedded required JARs when a cached release uses the same filename.
fn merge_mod_policy(distribution: &Value, bundled: &Value) -> Result<Value, String> {
    let mut effective = distribution.clone();
    if descriptor_size(distribution, "sequence")? >= descriptor_size(bundled, "sequence")? {
        return Ok(effective);
    }
    let Some(channels) = effective.get_mut("channels").and_then(Value::as_object_mut) else {
        return Err("배포 정책에 채널이 없습니다.".to_string());
    };
    for (name, channel) in channels {
        let Some(policy) = bundled
            .get("channels")
            .and_then(|channels| channels.get(name))
            .and_then(|channel| channel.get("modpackManifest"))
        else {
            continue;
        };
        let Some(manifest) = channel.get_mut("modpackManifest") else {
            continue;
        };
        if manifest.get("minecraftVersion") != policy.get("minecraftVersion")
            || manifest.get("loader") != policy.get("loader")
            || manifest.get("files").and_then(Value::as_array).is_none()
        {
            continue;
        }
        validate_modpack_manifest(policy, false)?;
        let files = manifest
            .get_mut("files")
            .and_then(Value::as_array_mut)
            .unwrap();
        for file in files.iter_mut() {
            if file.get("kind").and_then(Value::as_str) != Some("mod") {
                continue;
            }
            if let Some(policy_entry) = file
                .get("path")
                .and_then(Value::as_str)
                .and_then(|path| managed_mod_entry(policy, path))
            {
                if cfg!(debug_assertions)
                    && mod_is_required(policy_entry)
                    && bundled_artifact(policy_entry).is_some()
                {
                    *file = policy_entry.clone();
                    continue;
                }
                file["required"] = json!(mod_is_required(policy_entry));
                for key in ["title", "projectUrl"] {
                    if let Some(value) = policy_entry.get(key) {
                        file[key] = value.clone();
                    }
                }
            }
        }
        for entry in mod_entries(policy) {
            if mod_is_required(entry)
                && bundled_artifact(entry).is_some()
                && !files.iter().any(|file| {
                    file.get("path")
                        .and_then(Value::as_str)
                        .is_some_and(|path| {
                            entry["path"]
                                .as_str()
                                .is_some_and(|target| path.eq_ignore_ascii_case(target))
                        })
                })
            {
                files.push(entry.clone());
            }
        }
    }
    Ok(effective)
}

pub(crate) fn ensure_bundled_required_mods(
    root: &Path,
    manifest: &Value,
    verification: &FileVerification,
) -> Result<(), String> {
    for entry in mod_entries(manifest).filter(|entry| mod_is_required(entry)) {
        // A newer signed release may have different bytes for this filename.
        // In that case its normal archive installer remains authoritative.
        let Some(bytes) = bundled_artifact(entry) else {
            continue;
        };
        let path = installed_managed_file_path(root, entry)?;
        if verification.check(root, &path, entry).is_ok() {
            continue;
        }
        ensure_parent_dir(&path)?;
        fs::write(&path, bytes)
            .map_err(|error| io_error("내장 필수 모드를 설치하지 못했습니다", &path, error))?;
    }
    Ok(())
}

// Migrate installations made before mod management was introduced. Capture
// the previous signed inventory before a new release overlays the mods folder.
pub(crate) fn seed_managed_mod_inventory(root: &Path, manifest: &Value) -> Result<(), String> {
    ensure_safe_profile_path(root, &root.join("mods"))?;
    if !root.join("mods").exists() {
        return Ok(());
    }
    let mut state = load_mod_state(root)?;
    if !state.managed_files.is_empty() {
        return Ok(());
    }
    for entry in mod_entries(manifest) {
        let path = installed_managed_file_path(root, entry)?;
        if !path.is_file()
            || !entry
                .get("sha256")
                .and_then(Value::as_str)
                .is_some_and(|hash| checksum_matches(&path, hash, ChecksumAlgorithm::Sha256))
        {
            continue;
        }
        let metadata = read_mod_metadata(&path);
        let key = descriptor_string(entry, "path")?.to_ascii_lowercase();
        if path
            .to_string_lossy()
            .to_ascii_lowercase()
            .ends_with(".jar.disabled")
        {
            state.disabled.insert(key);
        }
        state.managed_files.push(json!({
            "kind": "mod", "path": entry["path"], "sha256": entry["sha256"],
            "modId": metadata_text(metadata.as_ref(), "id")
        }));
    }
    if !state.managed_files.is_empty() {
        save_mod_state(root, &state)?;
    }
    Ok(())
}

// Hashes are checked by the installer before reconciliation. For an unchanged,
// flat mod directory one enumeration can answer all active/disabled path checks.
fn mod_layout_is_current(mods_root: &Path, manifest: &Value, state: &ModState) -> bool {
    if state.managed_files.is_empty() || state.managed_files.len() != mod_entries(manifest).count()
    {
        return false;
    }
    let Ok(entries) = fs::read_dir(mods_root) else {
        return false;
    };
    let mut names = HashSet::new();
    for entry in entries {
        let Ok(entry) = entry else { return false };
        let Ok(metadata) = entry.metadata() else {
            return false;
        };
        if is_profile_link(&metadata) || !metadata.is_file() {
            return false;
        }
        names.insert(entry.file_name().to_string_lossy().to_ascii_lowercase());
    }
    let mut ids = HashSet::new();
    for (entry, saved) in mod_entries(manifest).zip(&state.managed_files) {
        if saved["kind"] != "mod"
            || saved["path"] != entry["path"]
            || saved["sha256"] != entry["sha256"]
        {
            return false;
        }
        let Some(id) = saved["modId"].as_str() else {
            return false;
        };
        if id.is_empty() || !ids.insert(id) {
            return false;
        }
        let Some(path) = entry["path"].as_str() else {
            return false;
        };
        let key = path.to_ascii_lowercase();
        let Some(name) = key.strip_prefix("mods/") else {
            return false;
        };
        let disabled = state.disabled.contains(&key);
        if (disabled && mod_is_required(entry))
            || names.contains(name) == disabled
            || names.contains(&format!("{name}.disabled")) != disabled
        {
            return false;
        }
    }
    true
}

pub(crate) fn reconcile_installed_mods(root: &Path, manifest: &Value) -> Result<bool, String> {
    let mods_root = root.join("mods");
    ensure_safe_profile_path(root, &mods_root)?;
    fs::create_dir_all(&mods_root).map_err(|error| error.to_string())?;
    let mut state = load_mod_state(root)?;
    if mod_layout_is_current(&mods_root, manifest, &state) {
        return Ok(false);
    }
    let mut files_changed = false;
    let previous_disabled = state.disabled.clone();
    let expected: HashSet<_> = mod_entries(manifest)
        .map(|entry| resolve_managed_target_path(root, entry).map(|path| mod_path_key(&path, root)))
        .collect::<Result<_, _>>()?;
    let mut disabled_ids = HashSet::new();
    let mut previous_mod_ids = HashMap::new();
    for previous in state
        .managed_files
        .iter()
        .filter(|entry| entry.get("kind").and_then(Value::as_str) == Some("mod"))
    {
        let path = resolve_managed_target_path(root, previous)?;
        let disabled = disabled_mod_path(&path);
        ensure_safe_profile_path(root, &path)?;
        ensure_safe_profile_path(root, &disabled)?;
        let key = mod_path_key(&path, root);
        if let (Some(path), Some(sha256), Some(id)) = (
            previous["path"].as_str(),
            previous["sha256"].as_str(),
            previous["modId"]
                .as_str()
                .filter(|id| !id.trim().is_empty()),
        ) {
            previous_mod_ids.insert((path, sha256), id);
        }
        if state.disabled.contains(&key) || disabled.exists() {
            if let Some(id) = previous.get("modId").and_then(Value::as_str) {
                disabled_ids.insert(id.to_string());
            }
        }
        if expected.contains(&key) {
            continue;
        }
        // Only remove an obsolete managed version if its bytes still match the
        // previous inventory. Files added or replaced by the user are retained.
        for candidate in [&path, &disabled] {
            if fs::metadata(candidate).is_ok_and(|metadata| metadata.is_file())
                && previous
                    .get("sha256")
                    .and_then(Value::as_str)
                    .is_some_and(|hash| {
                        checksum_matches(candidate, hash, ChecksumAlgorithm::Sha256)
                    })
            {
                fs::remove_file(candidate).map_err(|error| error.to_string())?;
                files_changed = true;
            }
        }
        state.disabled.remove(&key);
    }
    let mut managed_files = Vec::new();
    for entry in mod_entries(manifest) {
        let path = resolve_managed_target_path(root, entry)?;
        let disabled = disabled_mod_path(&path);
        ensure_safe_profile_path(root, &path)?;
        ensure_safe_profile_path(root, &disabled)?;
        let key = mod_path_key(&path, root);
        let disabled_exists = disabled.exists();
        let mod_id = entry["path"]
            .as_str()
            .zip(entry["sha256"].as_str())
            .and_then(|identity| previous_mod_ids.get(&identity))
            .map(|id| id.to_string())
            .or_else(|| {
                let jar = if disabled_exists && !path.exists() {
                    &disabled
                } else {
                    &path
                };
                metadata_text(read_mod_metadata(jar).as_ref(), "id")
            });
        let enabled = mod_is_required(entry)
            || !(state.disabled.contains(&key)
                || disabled_exists
                || mod_id.as_ref().is_some_and(|id| disabled_ids.contains(id)));
        let (source, target) = if enabled {
            (&disabled, &path)
        } else {
            (&path, &disabled)
        };
        if enabled {
            state.disabled.remove(&key);
        } else {
            state.disabled.insert(key);
        }
        if source.exists() {
            files_changed = true;
            if target.exists() {
                // An archive repair installed a fresh active copy. Preserve
                // the selected state while keeping the newly verified bytes.
                if enabled {
                    fs::remove_file(source).map_err(|error| error.to_string())?;
                } else {
                    fs::remove_file(target).map_err(|error| error.to_string())?;
                    fs::rename(source, target).map_err(|error| error.to_string())?;
                }
            } else {
                fs::rename(source, target).map_err(|error| error.to_string())?;
            }
        }
        managed_files.push(json!({
            "kind": "mod", "path": entry["path"], "sha256": entry["sha256"], "modId": mod_id
        }));
    }
    if state.managed_files != managed_files || state.disabled != previous_disabled {
        state.managed_files = managed_files;
        save_mod_state(root, &state)?;
    }
    Ok(files_changed)
}

// Keep locally installed content and mod preferences when replacing the profile.
pub(crate) fn preserve_profile_content(current: &Path, staged: &Path) -> Result<(), String> {
    fn copy_file(source: &Path, target: &Path, target_root: &Path) -> Result<(), String> {
        let input =
            open_local_file(source, OpenOptions::new().read(true)).map_err(|e| e.to_string())?;
        let size = input.metadata().map_err(|e| e.to_string())?.len();
        write_profile_entry(target_root, target, input, size, false)
    }

    fn copy_directory(
        root: &Path,
        source: &Path,
        target: &Path,
        target_root: &Path,
    ) -> Result<(), String> {
        ensure_safe_profile_path(root, source)?;
        ensure_safe_profile_path(target_root, target)?;
        fs::create_dir_all(target).map_err(|error| error.to_string())?;
        for entry in fs::read_dir(source).map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            let source = entry.path();
            let target = target.join(entry.file_name());
            ensure_safe_profile_path(root, &source)?;
            ensure_safe_profile_path(target_root, &target)?;
            if entry
                .file_type()
                .map_err(|error| error.to_string())?
                .is_dir()
            {
                copy_directory(root, &source, &target, target_root)?;
            } else {
                copy_file(&source, &target, target_root)?;
            }
        }
        Ok(())
    }
    for kind in ["mod", "shaderpack", "resourcepack", "config"] {
        let source = managed_file_allowed_root(current, kind);
        ensure_safe_profile_path(current, &source)?;
        if source.exists() {
            let target = managed_file_allowed_root(staged, kind);
            copy_directory(current, &source, &target, staged)?;
        }
    }
    // Integrity repair can replace the whole client profile, even during a runtime update.
    for name in ["saves", "screenshots", "backups"] {
        let source = current.join(name);
        ensure_safe_profile_path(current, &source)?;
        if source.exists() {
            copy_directory(current, &source, &staged.join(name), staged)?;
        }
    }
    let options = current.join("options.txt");
    ensure_safe_profile_path(current, &options)?;
    if options.is_file() {
        let target = staged.join("options.txt");
        ensure_safe_profile_path(staged, &target)?;
        copy_file(&options, &target, staged)?;
    }
    let state_path = ensure_mod_state_paths(current)?;
    if state_path.exists()
        || state_temp_path(&state_path).exists()
        || state_backup_path(&state_path).exists()
    {
        save_mod_state(staged, &load_mod_state(current)?)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestProfile(PathBuf);

    impl TestProfile {
        fn new(label: &str) -> Self {
            let root = std::env::temp_dir().join(format!(
                "egoverse-mods-{label}-{}-{}",
                std::process::id(),
                now_ms()
            ));
            fs::create_dir_all(root.join("mods")).unwrap();
            Self(root)
        }
    }

    impl Drop for TestProfile {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write_mod(root: &Path, file_name: &str, id: &str, required: bool) -> Value {
        let path = root.join("mods").join(file_name);
        ensure_parent_dir(&path).unwrap();
        let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
        zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(json!({ "schemaVersion": 1, "id": id, "name": format!("Mod {id}"), "version": "1.2.3" }).to_string().as_bytes()).unwrap();
        zip.finish().unwrap();
        json!({
            "kind": "mod", "path": format!("mods/{file_name}"), "required": required,
            "size": fs::metadata(&path).unwrap().len(), "sha256": sha256_file(&path).unwrap()
        })
    }

    fn mod_jar(metadata: Value, nested: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("fabric.mod.json", options).unwrap();
        zip.write_all(metadata.to_string().as_bytes()).unwrap();
        for (name, bytes) in nested {
            zip.start_file(*name, options).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn nested_mods_share_their_budget_and_cannot_repeat_the_same_entry() {
        let child = mod_jar(json!({"id": "child"}), &[]);
        let size = child.len() as u64;
        let parent = mod_jar(
            json!({"id":"parent", "jars":[
                {"file":"one.jar"}, {"file":"one.jar"}, {"file":"two.jar"}
            ]}),
            &[("one.jar", child.clone()), ("two.jar", child)],
        );
        for (files, bytes, count) in [
            (4, size * 2, 2),
            (1, size * 2, 1),
            (4, size, 1),
            (4, size - 1, 0),
        ] {
            let links =
                read_mod_links(io::Cursor::new(&parent), 0, &mut JarBudget { files, bytes })
                    .unwrap();
            assert_eq!(links.nested.len(), count);
        }
    }

    #[test]
    fn dependents_follow_indirect_requirements_and_accept_other_providers() {
        let root = TestProfile::new("dependents");
        let save = |file: &str, metadata: Value, nested: &[(&str, Vec<u8>)]| {
            let path = root.0.join("mods").join(file);
            ensure_parent_dir(&path).unwrap();
            fs::write(path, mod_jar(metadata, nested)).unwrap();
        };
        save(
            "lib.jar",
            json!({ "id": "lib", "name": "Lib", "provides": ["old-lib"], "depends": { "minecraft": "*" } }),
            &[],
        );
        save(
            "bridge.jar",
            json!({ "id": "bridge", "name": "Bridge", "depends": { "old-lib": ">=1" } }),
            &[],
        );
        save(
            "feature.jar",
            json!({ "id": "feature", "name": "Feature", "depends": { "bridge": "*", "java": ">=25" } }),
            &[],
        );
        save(
            "optional.jar",
            json!({ "id": "optional", "name": "Optional", "recommends": { "lib": "*" } }),
            &[],
        );
        save(
            "broken.jar",
            json!({ "id": "broken", "name": "Off", "depends": { "lib": "*" } }),
            &[],
        );
        save("text.jar", json!({ "id": "text", "name": "Text" }), &[]);
        save(
            "reader.jar",
            json!({ "id": "reader", "name": "Reader", "depends": { "text": "*" } }),
            &[],
        );
        let text = mod_jar(json!({ "id": "text" }), &[]);
        save(
            "menu.jar",
            json!({ "id": "menu", "name": "Menu", "jars": [{ "file": "META-INF/jars/text.jar" }] }),
            &[("META-INF/jars/text.jar", text)],
        );
        set_installed_mod_enabled(&root.0, &json!({}), "broken.jar", false).unwrap();
        let dependents = |file: &str| {
            let catalog = installed_mods_catalog(&root.0, &json!({}), true).unwrap();
            let mods = catalog["mods"].as_array().unwrap();
            mods.iter().find(|item| item["fileName"] == file).unwrap()["dependents"].clone()
        };
        assert_eq!(dependents("lib.jar"), json!(["Bridge", "Feature"]));
        assert_eq!(dependents("bridge.jar"), json!(["Feature"]));
        assert_eq!(dependents("feature.jar"), json!([]));
        assert_eq!(dependents("text.jar"), json!([]));
        set_installed_mod_enabled(&root.0, &json!({}), "text.jar", false).unwrap();
        assert_eq!(dependents("menu.jar"), json!(["Reader"]));
        set_installed_mod_enabled(&root.0, &json!({}), "broken.jar", true).unwrap();
        assert_eq!(dependents("lib.jar"), json!(["Bridge", "Feature", "Off"]));

        // Fabric Loader has its own MixinExtras, so losing a nested copy breaks nothing.
        let extras = mod_jar(json!({ "id": "mixinextras" }), &[]);
        save(
            "carrier.jar",
            json!({ "id": "carrier", "name": "Carrier", "jars": [{ "file": "META-INF/jars/extras.jar" }] }),
            &[("META-INF/jars/extras.jar", extras)],
        );
        save(
            "user.jar",
            json!({ "id": "user", "name": "User", "depends": { "mixinextras": "*" } }),
            &[],
        );
        assert_eq!(dependents("carrier.jar"), json!([]));
    }

    #[test]
    fn old_all_required_cache_uses_signed_bundled_policy_for_display_toggles_and_launch() {
        let root = TestProfile::new("stale-policy");
        let bundled = read_bundled_distribution_manifest().unwrap();
        let mut remote = bundled.as_ref().clone();
        remote["sequence"] = json!(3);
        remote["releaseTag"] = json!("1.0.2");
        let policy = &bundled["channels"]["stable"]["modpackManifest"];
        let optional_paths: Vec<_> = mod_entries(policy)
            .filter(|entry| !mod_is_required(entry))
            .take(2)
            .map(|entry| {
                entry["path"]
                    .as_str()
                    .unwrap()
                    .strip_prefix("mods/")
                    .unwrap()
                    .to_string()
            })
            .collect();
        let files: Vec<_> = optional_paths
            .iter()
            .enumerate()
            .map(|(index, name)| write_mod(&root.0, name, &format!("optional_{index}"), true))
            .collect();
        remote["channels"]["stable"]["modpackManifest"]["files"] = json!(files);
        let original = remote.clone();
        let effective = apply_bundled_mod_policy(&remote).unwrap();
        assert_eq!(remote, original, "the signed cache must remain unchanged");
        assert_eq!(
            effective["channels"]["stable"]["releaseArchives"],
            remote["channels"]["stable"]["releaseArchives"]
        );
        let manifest = &effective["channels"]["stable"]["modpackManifest"];
        assert_eq!(
            mod_entries(manifest)
                .filter(|entry| mod_is_required(entry))
                .count(),
            1
        );
        let before = installed_mods_catalog(&root.0, manifest, true).unwrap();
        assert!(before["mods"]
            .as_array()
            .unwrap()
            .iter()
            .all(|mod_| mod_["required"] == false));
        ensure_bundled_required_mods(&root.0, manifest, &FileVerification::default()).unwrap();
        let required = mod_entries(manifest)
            .find(|entry| mod_is_required(entry))
            .unwrap();
        let required_path = resolve_managed_target_path(&root.0, required).unwrap();
        assert_eq!(
            fs::read(&required_path).unwrap(),
            bundled_artifact(required).unwrap()
        );
        let catalog = installed_mods_catalog(&root.0, manifest, true).unwrap();
        let required_rows: Vec<_> = catalog["mods"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|mod_| mod_["required"] == true)
            .collect();
        assert_eq!(required_rows.len(), 1);
        assert_eq!(required_rows[0]["name"], "Kokonut Client");
        set_installed_mod_enabled(&root.0, manifest, &optional_paths[0], false).unwrap();
        assert!(
            invalid_release_archive_keys(&root.0, manifest, &FileVerification::default())
                .unwrap()
                .is_empty()
        );
        for _ in 0..2 {
            ensure_bundled_required_mods(&root.0, manifest, &FileVerification::default()).unwrap();
            reconcile_installed_mods(&root.0, manifest).unwrap();
        }
        assert!(disabled_mod_path(&root.0.join("mods").join(&optional_paths[0])).exists());
        assert!(set_installed_mod_enabled(
            &root.0,
            manifest,
            required_rows[0]["fileName"].as_str().unwrap(),
            false
        )
        .is_err());
    }

    #[cfg(debug_assertions)]
    #[test]
    fn cached_same_filename_cannot_restore_an_older_client_in_debug() {
        let bundled = read_bundled_distribution_manifest().unwrap();
        let mut old = bundled.as_ref().clone();
        old["sequence"] = json!(4);
        let files = old["channels"]["stable"]["modpackManifest"]["files"]
            .as_array_mut()
            .unwrap();
        let client = files
            .iter_mut()
            .find(|f| bundled_artifact(f).is_some() && mod_is_required(f))
            .unwrap();
        client["sha256"] = json!("0".repeat(64));
        client["size"] = json!(42);
        let effective = merge_mod_policy(&old, &bundled).unwrap();
        let manifest = &effective["channels"]["stable"]["modpackManifest"];
        let required = mod_entries(manifest).find(|f| mod_is_required(f)).unwrap();
        let root = TestProfile::new("old-client");
        let path = resolve_managed_target_path(&root.0, required).unwrap();
        ensure_parent_dir(&path).unwrap();
        fs::write(&path, [0; 42]).unwrap();
        ensure_bundled_required_mods(&root.0, manifest, &FileVerification::default()).unwrap();
        assert_eq!(fs::read(path).unwrap(), bundled_artifact(required).unwrap());
        assert_eq!(
            effective["channels"]["stable"]["releaseArchives"],
            old["channels"]["stable"]["releaseArchives"]
        );
    }

    #[test]
    fn newer_remote_policies_and_other_game_versions_are_not_overridden() {
        let bundled = read_bundled_distribution_manifest().unwrap();
        let bundled_sequence = descriptor_size(&bundled, "sequence").unwrap();
        for sequence in [bundled_sequence, bundled_sequence + 1] {
            let mut remote = bundled.as_ref().clone();
            remote["sequence"] = json!(sequence);
            for file in remote["channels"]["stable"]["modpackManifest"]["files"]
                .as_array_mut()
                .unwrap()
            {
                file["required"] = json!(true);
            }
            assert_eq!(merge_mod_policy(&remote, &bundled).unwrap(), remote);
        }
        let mut other_game = bundled.as_ref().clone();
        other_game["sequence"] = json!(bundled_sequence - 1);
        other_game["channels"]["stable"]["modpackManifest"]["minecraftVersion"] =
            json!("different");
        assert_eq!(merge_mod_policy(&other_game, &bundled).unwrap(), other_game);
        let mut other_loader = bundled.as_ref().clone();
        other_loader["sequence"] = json!(bundled_sequence - 1);
        other_loader["channels"]["stable"]["modpackManifest"]["loader"] = json!("different");
        assert_eq!(
            merge_mod_policy(&other_loader, &bundled).unwrap(),
            other_loader
        );
    }

    #[test]
    fn catalog_reads_real_jars_disabled_files_and_custom_mods() {
        let root = TestProfile::new("catalog");
        let required = write_mod(&root.0, "core.jar", "core", true);
        write_mod(&root.0, "local.jar", "local", false);
        fs::rename(
            root.0.join("mods/local.jar"),
            root.0.join("mods/local.jar.disabled"),
        )
        .unwrap();
        fs::write(root.0.join("mods/notes.txt"), "ignored").unwrap();
        fs::write(root.0.join("mods/unknown.jar"), "not a zip").unwrap();
        let catalog =
            installed_mods_catalog(&root.0, &json!({ "files": [required] }), true).unwrap();
        let mods = catalog["mods"].as_array().unwrap();
        assert_eq!(mods.len(), 3);
        assert_eq!(mods[0]["name"], "Mod core");
        assert_eq!(mods[0]["version"], "1.2.3");
        assert_eq!(mods[0]["required"], true);
        let local = mods
            .iter()
            .find(|item| item["fileName"] == "local.jar")
            .unwrap();
        assert_eq!(local["managed"], false);
        assert_eq!(local["enabled"], false);
        assert_eq!(local["required"], false);
        assert!(mods.iter().any(|item| item["name"] == "unknown.jar"));
    }

    #[test]
    fn catalog_reads_bounded_jar_icons_authors_and_trusted_original_project_links() {
        let root = TestProfile::new("presentation");
        let path = root.0.join("mods/example.jar");
        let png = base64::engine::general_purpose::STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aN1cAAAAASUVORK5CYII=").unwrap();
        let metadata = json!({"id":"example","name":"Example","version":"2.0", "authors":["Alice",{"name":"Bob"}],"icon":{"64":"assets/icon.png"},"contact":{"homepage":"https://evil.invalid"}});
        let mut archive = zip::ZipWriter::new(File::create(&path).unwrap());
        archive
            .start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        archive.write_all(metadata.to_string().as_bytes()).unwrap();
        archive
            .start_file("assets/icon.png", zip::write::SimpleFileOptions::default())
            .unwrap();
        archive.write_all(&png).unwrap();
        archive.finish().unwrap();
        let manifest = json!({"files":[{"kind":"mod","path":"mods/example.jar","required":false,"projectUrl":"https://modrinth.com/mod/example"}]});
        let catalog = installed_mods_catalog(&root.0, &manifest, true).unwrap();
        assert_eq!(catalog["mods"][0]["authors"], json!(["Alice", "Bob"]));
        assert_eq!(
            catalog["mods"][0]["projectUrl"],
            "https://modrinth.com/mod/example"
        );
        assert_eq!(
            catalog["mods"][0]["icon"],
            format!(
                "data:image/png;base64,{}",
                base64::engine::general_purpose::STANDARD.encode(&png)
            )
        );
        for icon in [
            "../outside.png",
            "https://evil.invalid/image.png",
            "/assets/icon.png",
            "assets\\icon.png",
        ] {
            assert!(mod_icon(&path, Some(&json!({"icon":icon}))).is_none());
        }
        for url in [
            "javascript:alert(1)",
            "http://modrinth.com/mod/example",
            "https://modrinth.com.evil.invalid",
            "https://user:password@github.com/example",
            "https://github.com:444/example",
        ] {
            assert!(mod_project_url(Some(&json!({"projectUrl":url})), None).is_none());
        }
    }

    #[test]
    fn fabric_metadata_with_multiline_descriptions_preserves_authors_and_icon_paths() {
        let metadata = parse_mod_metadata(b"{\"description\":\"line one\nline two\",\"authors\":[{\"name\":\"Traben\"}],\"icon\":\"assets/icon.png\"}").unwrap();
        assert_eq!(metadata["description"], "line one\nline two");
        assert_eq!(mod_authors(Some(&metadata)), vec!["Traben"]);
        assert_eq!(metadata["icon"], "assets/icon.png");
        assert!(parse_mod_metadata(b"{malformed}").is_none());
    }

    #[test]
    fn kokonut_uses_the_user_supplied_logo_and_ping_pong_credit_without_changing_the_jar() {
        let root = TestProfile::new("kokonut-display");
        write_mod(&root.0, "renamed-kokonut.jar", "kokonut_client", false);
        let path = root.0.join("mods/renamed-kokonut.jar");
        let before = sha256_file(&path).unwrap();
        let catalog = installed_mods_catalog(&root.0, &json!({}), true).unwrap();
        assert_eq!(catalog["mods"][0]["authors"], json!(["Ping_Pong"]));
        assert!(catalog["mods"][0]["icon"]
            .as_str()
            .unwrap()
            .starts_with("data:image/jpeg;base64,"));
        assert_eq!(
            catalog["mods"][0]["required"], false,
            "display overrides must not change policy"
        );
        assert_eq!(sha256_file(&path).unwrap(), before);
    }

    #[test]
    fn reconciliation_reuses_the_mod_id_and_skips_an_unchanged_state_write() {
        let root = TestProfile::new("cached-mod-id");
        let entry = write_mod(&root.0, "optional.jar", "actual", false);
        let manifest = json!({ "files": [entry] });
        reconcile_installed_mods(&root.0, &manifest).unwrap();

        let mut state = load_mod_state(&root.0).unwrap();
        state.managed_files[0]["modId"] = json!("cached");
        save_mod_state(&root.0, &state).unwrap();
        let path = root.0.join(MOD_STATE_FILE);
        OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::from_secs(1_600_000_000))
            .unwrap();
        let modified = fs::metadata(&path).unwrap().modified().unwrap();

        reconcile_installed_mods(&root.0, &manifest).unwrap();
        assert_eq!(
            load_mod_state(&root.0).unwrap().managed_files[0]["modId"],
            "cached"
        );
        assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), modified);

        let changed = write_mod(&root.0, "optional.jar", "replacement", false);
        reconcile_installed_mods(&root.0, &json!({ "files": [changed] })).unwrap();
        assert_eq!(
            load_mod_state(&root.0).unwrap().managed_files[0]["modId"],
            "replacement"
        );
    }

    #[test]
    fn unchanged_layout_handles_toggles_but_detects_new_policy_and_duplicate_copies() {
        let root = TestProfile::new("layout");
        let mods = root.0.join("mods");
        let entry = write_mod(&root.0, "Example.jar", "example", false);
        let mut manifest = json!({"files": [entry]});
        reconcile_installed_mods(&root.0, &manifest).unwrap();
        set_installed_mod_enabled(&root.0, &manifest, "Example.jar", false).unwrap();
        let state = load_mod_state(&root.0).unwrap();
        assert!(mod_layout_is_current(&mods, &manifest, &state));
        write_mod(&root.0, "Example.jar", "example", false);
        assert!(!mod_layout_is_current(&mods, &manifest, &state));
        assert!(reconcile_installed_mods(&root.0, &manifest).unwrap());
        assert!(mod_layout_is_current(&mods, &manifest, &state));
        manifest["files"][0]["required"] = json!(true);
        assert!(!mod_layout_is_current(&mods, &manifest, &state));
        assert!(reconcile_installed_mods(&root.0, &manifest).unwrap());
        assert!(mods.join("Example.jar").exists());
        assert!(!mods.join("Example.jar.disabled").exists());
    }

    #[test]
    fn optional_toggle_preserves_bytes_and_is_not_reinstalled_on_next_launch() {
        let root = TestProfile::new("optional");
        let optional = write_mod(&root.0, "optional.jar", "optional", false);
        let manifest = json!({ "files": [optional.clone()] });
        reconcile_installed_mods(&root.0, &manifest).unwrap();
        set_installed_mod_enabled(&root.0, &manifest, "optional.jar", false).unwrap();
        assert!(!root.0.join("mods/optional.jar").exists());
        assert_eq!(
            invalid_release_archive_keys(&root.0, &manifest, &FileVerification::default()).unwrap(),
            Vec::<&str>::new()
        );
        assert!(!ensure_managed_file_installed(
            &root.0,
            &root.0,
            &optional,
            false,
            &FileVerification::default()
        )
        .unwrap());
        reconcile_installed_mods(&root.0, &manifest).unwrap();
        assert!(!root.0.join("mods/optional.jar").exists());
        assert_eq!(
            sha256_file(&root.0.join("mods/optional.jar.disabled")).unwrap(),
            optional["sha256"].as_str().unwrap()
        );
        set_installed_mod_enabled(&root.0, &manifest, "optional.jar", true).unwrap();
        assert!(root.0.join("mods/optional.jar").exists());
        assert!(!root.0.join("mods/optional.jar.disabled").exists());
    }

    #[test]
    fn required_policy_rejects_ipc_disable_and_overrides_tampered_local_preferences() {
        let root = TestProfile::new("required");
        let required = write_mod(&root.0, "Core.jar", "core", true);
        let manifest = json!({ "files": [required] });
        assert!(
            set_installed_mod_enabled(&root.0, &manifest, "Core.jar", false)
                .unwrap_err()
                .contains("필수")
        );
        assert!(
            set_installed_mod_enabled(&root.0, &manifest, "core.JAR", false)
                .unwrap_err()
                .contains("필수")
        );
        let mut state = ModState::default();
        state.disabled.insert("mods/core.jar".to_string());
        save_mod_state(&root.0, &state).unwrap();
        fs::rename(
            root.0.join("mods/Core.jar"),
            root.0.join("mods/Core.jar.disabled"),
        )
        .unwrap();
        assert!(
            invalid_release_archive_keys(&root.0, &manifest, &FileVerification::default())
                .unwrap()
                .is_empty()
        );
        reconcile_installed_mods(&root.0, &manifest).unwrap();
        assert!(root.0.join("mods/Core.jar").exists());
        assert!(!root.0.join("mods/Core.jar.disabled").exists());
        assert!(load_mod_state(&root.0).unwrap().disabled.is_empty());
        assert!(mod_is_required(&json!({ "required": "false" })));
        assert!(mod_is_required(&json!({})));
    }

    #[test]
    fn archive_repair_keeps_disabled_choices_and_custom_mods_but_replaces_corrupt_bytes() {
        let root = TestProfile::new("repair");
        let optional = write_mod(&root.0, "optional.jar", "optional", false);
        let manifest = json!({ "files": [optional.clone()] });
        write_mod(&root.0, "custom.jar", "custom", false);
        set_installed_mod_enabled(&root.0, &manifest, "optional.jar", false).unwrap();
        fs::write(root.0.join("mods/optional.jar.disabled"), "corrupt").unwrap();
        assert_eq!(
            invalid_release_archive_keys(&root.0, &manifest, &FileVerification::default()).unwrap(),
            vec!["mods"]
        );
        write_mod(&root.0, "optional.jar", "optional", false);
        reconcile_installed_mods(&root.0, &manifest).unwrap();
        assert!(!root.0.join("mods/optional.jar").exists());
        assert_eq!(
            sha256_file(&root.0.join("mods/optional.jar.disabled")).unwrap(),
            optional["sha256"].as_str().unwrap()
        );
        assert!(root.0.join("mods/custom.jar").exists());
    }

    #[test]
    fn upgrades_remove_only_obsolete_managed_bytes_and_keep_disabled_mod_ids() {
        let root = TestProfile::new("upgrade");
        let old = write_mod(&root.0, "example-1.jar", "example", false);
        let removed = write_mod(&root.0, "removed.jar", "removed", false);
        let replaced = write_mod(&root.0, "replaced.jar", "replaced", false);
        let previous = json!({ "files": [old, removed, replaced] });
        reconcile_installed_mods(&root.0, &previous).unwrap();
        set_installed_mod_enabled(&root.0, &previous, "example-1.jar", false).unwrap();
        fs::write(root.0.join("mods/replaced.jar"), "user replacement").unwrap();
        let next = write_mod(&root.0, "example-2.jar", "example", false);
        reconcile_installed_mods(&root.0, &json!({ "files": [next] })).unwrap();
        assert!(!root.0.join("mods/example-1.jar.disabled").exists());
        assert!(!root.0.join("mods/removed.jar").exists());
        assert!(root.0.join("mods/example-2.jar.disabled").exists());
        assert_eq!(
            fs::read_to_string(root.0.join("mods/replaced.jar")).unwrap(),
            "user replacement"
        );
    }

    #[test]
    fn existing_installations_seed_the_previous_signed_inventory_before_an_upgrade() {
        let root = TestProfile::new("migrate");
        let previous = write_mod(&root.0, "example-1.jar", "example", false);
        let replaced = write_mod(&root.0, "replacement.jar", "replacement", false);
        fs::write(root.0.join("mods/replacement.jar"), b"custom replacement").unwrap();
        fs::rename(
            root.0.join("mods/example-1.jar"),
            root.0.join("mods/example-1.jar.disabled"),
        )
        .unwrap();
        seed_managed_mod_inventory(&root.0, &json!({ "files": [previous, replaced] })).unwrap();
        assert_eq!(load_mod_state(&root.0).unwrap().managed_files.len(), 1);
        let next = write_mod(&root.0, "example-2.jar", "example", false);
        let next_manifest = json!({ "files": [next] });
        seed_managed_mod_inventory(&root.0, &next_manifest).unwrap();
        assert_eq!(
            load_mod_state(&root.0).unwrap().managed_files[0]["path"],
            "mods/example-1.jar"
        );
        reconcile_installed_mods(&root.0, &next_manifest).unwrap();
        assert!(!root.0.join("mods/example-1.jar.disabled").exists());
        assert!(root.0.join("mods/example-2.jar.disabled").exists());
        assert_eq!(
            fs::read(root.0.join("mods/replacement.jar")).unwrap(),
            b"custom replacement"
        );
    }

    #[test]
    fn profile_replacement_copies_installed_content_and_preferences() {
        let current = TestProfile::new("preserve-current");
        let staged = TestProfile::new("preserve-staged");
        let optional = write_mod(&current.0, "optional.jar", "optional", false);
        let manifest = json!({ "files": [optional] });
        set_installed_mod_enabled(&current.0, &manifest, "optional.jar", false).unwrap();
        write_mod(&current.0, "custom.jar", "custom", false);
        fs::write(current.0.join("options.txt"), "renderDistance:18\n").unwrap();
        fs::create_dir(current.0.join("config")).unwrap();
        fs::write(
            current.0.join("config/iris.properties"),
            "enableShaders=true",
        )
        .unwrap();
        for folder in ["shaderpacks", "resourcepacks"] {
            fs::create_dir(current.0.join(folder)).unwrap();
            fs::write(current.0.join(folder).join("custom.zip"), folder).unwrap();
        }
        let personal = [
            "saves/world/level.dat",
            "screenshots/shot.png",
            "backups/backup.zip",
        ];
        for path in personal {
            let source = current.0.join(path);
            ensure_parent_dir(&source).unwrap();
            fs::write(source, b"personal").unwrap();
        }
        preserve_profile_content(&current.0, &staged.0).unwrap();
        for root in [&current.0, &staged.0] {
            for path in personal {
                assert_eq!(fs::read(root.join(path)).unwrap(), b"personal");
            }
            assert_eq!(
                fs::read_to_string(root.join("options.txt")).unwrap(),
                "renderDistance:18\n"
            );
            assert_eq!(
                fs::read_to_string(root.join("config/iris.properties")).unwrap(),
                "enableShaders=true"
            );
            assert!(root.join("mods/optional.jar.disabled").exists());
            assert!(root.join("mods/custom.jar").exists());
            for folder in ["shaderpacks", "resourcepacks"] {
                assert_eq!(
                    fs::read(root.join(folder).join("custom.zip")).unwrap(),
                    folder.as_bytes()
                );
            }
            assert!(load_mod_state(root)
                .unwrap()
                .disabled
                .contains("mods/optional.jar"));
        }
    }

    #[test]
    fn unsafe_paths_duplicate_files_and_corrupt_preferences_do_not_change_any_jars() {
        let root = TestProfile::new("invalid");
        write_mod(&root.0, "test.jar", "test", false);
        for file_name in [
            "../test.jar",
            "folder/../../test.jar",
            "C:/test.jar",
            "test.jar:stream",
            "test.jar.disabled",
            "sub\\test.jar",
            "/test.jar",
        ] {
            assert!(
                set_installed_mod_enabled(&root.0, &json!({}), file_name, false).is_err(),
                "{file_name}"
            );
        }
        fs::write(
            root.0.join("mods/test.jar.disabled"),
            "existing disabled file",
        )
        .unwrap();
        assert!(set_installed_mod_enabled(&root.0, &json!({}), "test.jar", false).is_err());
        fs::remove_file(root.0.join("mods/test.jar.disabled")).unwrap();
        fs::write(root.0.join(MOD_STATE_FILE), "invalid json").unwrap();
        assert!(set_installed_mod_enabled(&root.0, &json!({}), "test.jar", false).is_err());
        assert!(root.0.join("mods/test.jar").exists());
        assert!(!root.0.join("mods/test.jar.disabled").exists());
    }

    #[test]
    fn mod_mutations_reject_running_games_launch_preparation_and_overlapping_writes() {
        let pending = AtomicBool::new(false);
        let launch_pending = AtomicBool::new(false);
        let process = AtomicU32::new(42);
        assert!(acquire_mod_change_permit(&pending, &launch_pending, &process).is_err());
        assert!(!pending.load(Ordering::SeqCst));
        process.store(0, Ordering::SeqCst);
        launch_pending.store(true, Ordering::SeqCst);
        assert!(acquire_mod_change_permit(&pending, &launch_pending, &process).is_err());
        assert!(!pending.load(Ordering::SeqCst));
        launch_pending.store(false, Ordering::SeqCst);
        let permit = acquire_mod_change_permit(&pending, &launch_pending, &process).unwrap();
        assert!(!launch_pending.load(Ordering::SeqCst));
        assert!(acquire_mod_change_permit(&pending, &launch_pending, &process).is_err());
        drop(permit);
        assert!(acquire_mod_change_permit(&pending, &launch_pending, &process).is_ok());
    }

    #[cfg(windows)]
    #[test]
    fn junctions_cannot_redirect_mod_changes_outside_the_profile() {
        let root = TestProfile::new("junction");
        let outside = TestProfile::new("junction-outside");
        write_mod(&outside.0, "outside.jar", "outside", false);
        let link = root.0.join("mods").join("linked");
        let result = Command::new("cmd.exe")
            .args(["/c", "mklink", "/J"])
            .arg(&link)
            .arg(outside.0.join("mods"))
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(
            set_installed_mod_enabled(&root.0, &json!({}), "linked/outside.jar", false).is_err()
        );
        assert!(outside.0.join("mods/outside.jar").exists());
        assert!(!outside.0.join("mods/outside.jar.disabled").exists());
        let archive_path = root.0.join("overlay.zip");
        let mut archive = zip::ZipWriter::new(File::create(&archive_path).unwrap());
        archive
            .start_file(
                "linked/outside.jar",
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
        archive.write_all(b"must not escape").unwrap();
        archive.finish().unwrap();
        assert!(extract_zip_file_with_limits(
            &archive_path,
            &root.0.join("mods"),
            CLIENT_ZIP_EXTRACTION_LIMITS
        )
        .is_err());
        assert_ne!(
            fs::read(outside.0.join("mods/outside.jar")).unwrap(),
            b"must not escape"
        );
        fs::remove_dir(link).unwrap();
    }
}
