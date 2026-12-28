use crate::*;
use std::os::windows::process::CommandExt;

const JAVA_OPTION_ENV: &[&str] = &[
    "JDK_JAVA_OPTIONS",
    "JAVA_TOOL_OPTIONS",
    "_JAVA_OPTIONS",
    "JDK_AOT_VM_OPTIONS",
    "CLASSPATH",
];
pub(crate) fn clear_java_environment(command: &mut Command) {
    for name in JAVA_OPTION_ENV {
        command.env_remove(name);
    }
    for name in [
        "DISTRIBUTION_ED25519_PRIVATE_KEY_PKCS8_B64",
        "DISCORD_BOT_TOKEN",
    ] {
        command.env_remove(name);
    }
}

#[test]
fn java_child_environment_drops_inherited_options_and_release_secrets() {
    let mut command = Command::new("java");
    let names = [
        "JAVA_TOOL_OPTIONS",
        "JDK_JAVA_OPTIONS",
        "_JAVA_OPTIONS",
        "DISTRIBUTION_ED25519_PRIVATE_KEY_PKCS8_B64",
    ];
    for name in names {
        command.env(name, "test");
    }
    clear_java_environment(&mut command);
    for name in names {
        assert!(command
            .get_envs()
            .any(|(key, value)| key == name && value.is_none()));
    }
}

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const VERIFY_SHARED_SPACES: &str = "-XX:+VerifySharedSpaces";
static FAILED_CACHE_PATHS: std::sync::LazyLock<Mutex<HashSet<PathBuf>>> =
    std::sync::LazyLock::new(|| Mutex::new(HashSet::new()));

pub(crate) fn runtime_supports_aot(java_executable: &Path, runtime_sha256: &str) -> bool {
    type ProbeResult = (PathBuf, String, bool);
    static PROBED_RUNTIME: Mutex<Option<ProbeResult>> = Mutex::new(None);
    let Ok(mut cached) = PROBED_RUNTIME.lock() else {
        return false;
    };
    if let Some((path, sha256, supported)) = cached.as_ref() {
        if path == java_executable && sha256 == runtime_sha256 {
            return *supported;
        }
    }

    let mut command = Command::new(java_executable);
    command
        .args(["-XX:+PrintFlagsFinal", "-version"])
        .creation_flags(CREATE_NO_WINDOW);
    clear_java_environment(&mut command);
    let supported = command.output().is_ok_and(|output| {
        output.status.success() && aot_flags_available(&output.stdout, &output.stderr)
    });
    *cached = Some((
        java_executable.to_path_buf(),
        runtime_sha256.to_string(),
        supported,
    ));
    supported
}

fn aot_flags_available(stdout: &[u8], stderr: &[u8]) -> bool {
    let stdout = String::from_utf8_lossy(stdout);
    let stderr = String::from_utf8_lossy(stderr);
    let java_25_or_later = stderr.lines().chain(stdout.lines()).any(|line| {
        let Some((_, version)) = line.split_once(" version \"") else {
            return false;
        };
        version
            .split(|ch: char| !ch.is_ascii_digit())
            .next()
            .and_then(|major| major.parse::<u32>().ok())
            .is_some_and(|major| major >= 25)
    });
    let has_flag = |name: &str| {
        stdout
            .lines()
            .chain(stderr.lines())
            .any(|line| line.split_ascii_whitespace().nth(1) == Some(name))
    };
    java_25_or_later
        && has_flag("AOTCache")
        && has_flag("AOTCacheOutput")
        && has_flag("VerifySharedSpaces")
}

fn use_launcher_aot(java_entry: &[String]) -> bool {
    // Temurin 25's 1-step -XX:AOTCacheOutput hangs during Fabric KnotClient startup on Windows;
    // keep launcher AOT opt-in until an upstream JDK fix is verified with Minecraft 26.3 + Fabric.
    if std::env::var("EGOVERSE_ENABLE_AOT_CACHE").as_deref() != Ok("1") {
        return false;
    }
    !JAVA_OPTION_ENV
        .iter()
        .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()))
        && !java_entry.iter().any(|arg| {
            [
                "-XX:AOT",
                "-XX:+AOT",
                "-XX:-AOT",
                "-Xshare:",
                "-XX:SharedArchiveFile",
                "-XX:-VerifySharedSpaces",
                "-Dfabric.addMods",
                "@",
            ]
            .iter()
            .any(|prefix| arg.starts_with(prefix))
        })
}

fn active_mods(root: &Path) -> Option<Vec<(String, FileStamp)>> {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Some(Vec::new()),
        Err(_) => return None,
    };
    let mut files = Vec::new();
    let mut directories = vec![entries];
    while let Some(entries) = directories.pop() {
        for entry in entries {
            let entry = entry.ok()?;
            let metadata = entry.metadata().ok()?;
            let path = entry.path();
            if is_profile_link(&metadata) {
                return None;
            }
            if metadata.is_dir() {
                directories.push(fs::read_dir(path).ok()?);
            } else if metadata.is_file()
                && path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("jar"))
            {
                files.push((
                    path.strip_prefix(root).ok()?.to_str()?.to_string(),
                    file_stamp(&path)?,
                ));
            }
        }
    }
    files.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    Some(files)
}

pub(crate) fn plan_aot_cache(
    data_directory: &Path,
    game_directory: &Path,
    java_executable: &Path,
    runtime: &Value,
    client_bundle: &Value,
    launch_plan: Option<&Value>,
    args: &LaunchArguments,
) -> Option<AotCache> {
    let java_entry = args.java_entry();
    if !use_launcher_aot(java_entry) {
        return None;
    }
    let runtime_sha256 = descriptor_required_sha256(runtime, "Runtime archive").ok()?;
    if !runtime_supports_aot(java_executable, runtime_sha256) {
        return None;
    }
    let mods = game_directory.join("mods");
    ensure_safe_profile_path(game_directory, &mods).ok()?;
    let mod_files = active_mods(&mods)?;
    let fingerprint_inputs = (
        1,
        std::env::consts::ARCH,
        runtime_sha256,
        client_bundle,
        launch_plan,
        game_directory.to_string_lossy(),
        java_entry,
        mod_files,
    );
    let fingerprint = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&fingerprint_inputs).ok()?)
    );
    AotCache::prepare(data_directory, &fingerprint)
}

pub(crate) struct AotCache {
    root: PathBuf,
    archive: PathBuf,
    disabled: PathBuf,
    training: Option<tempfile::TempDir>,
}

impl AotCache {
    fn prepare(data_directory: &Path, fingerprint: &str) -> Option<Self> {
        let data_directory = std::path::absolute(data_directory).ok()?;
        let root = data_directory.join("cache").join("aot");
        // HotSpot expands these sequences in archive filenames.
        if ["%p", "%t"]
            .iter()
            .any(|pattern| root.to_string_lossy().contains(pattern))
        {
            return None;
        }
        let archive = root.join(format!("{fingerprint}.aot"));
        let disabled = root.join(format!("{fingerprint}.failed"));
        if FAILED_CACHE_PATHS.lock().ok()?.contains(&disabled) {
            return None;
        }
        ensure_safe_profile_path(&data_directory, &archive).ok()?;
        if !matches!(fs::symlink_metadata(&disabled), Err(error) if error.kind() == io::ErrorKind::NotFound)
        {
            return None;
        }
        let mut cache = Self {
            root,
            archive,
            disabled,
            training: None,
        };
        if cache.archive.exists() {
            if !valid_aot_archive(&cache.archive) {
                cache.disable();
                return None;
            }
        } else {
            fs::create_dir_all(&cache.root).ok()?;
            cache.training = Some(
                tempfile::Builder::new()
                    .prefix("training-")
                    .tempdir_in(&cache.root)
                    .ok()?,
            );
        }
        Some(cache)
    }

    pub(crate) fn configure(&self, command: &mut Command) {
        command.arg(self.argument());
        if self.training.is_none() {
            command.arg(VERIFY_SHARED_SPACES);
        }
    }

    fn argument(&self) -> String {
        match &self.training {
            Some(directory) => format!(
                "-XX:AOTCacheOutput={}",
                display_path(&directory.path().join("game.aot"))
            ),
            None => format!("-XX:AOTCache={}", display_path(&self.archive)),
        }
    }

    pub(crate) fn disable(&self) {
        let marker_written = ensure_safe_profile_path(&self.root, &self.disabled).is_ok()
            && OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&self.disabled)
                .is_ok();
        if !marker_written {
            if let Ok(mut paths) = FAILED_CACHE_PATHS.lock() {
                paths.insert(self.disabled.clone());
            }
        }
        if ensure_safe_profile_path(&self.root, &self.archive).is_ok() {
            let _ = remove_file_if_exists(&self.archive);
        }
    }

    pub(crate) fn promote_training_archive(&self) {
        let Some(directory) = &self.training else {
            return;
        };
        let output = directory.path().join("game.aot");
        if ensure_safe_profile_path(&self.root, &output).is_err()
            || ensure_safe_profile_path(&self.root, &self.archive).is_err()
            || !valid_aot_archive(&output)
            || fs::rename(&output, &self.archive).is_err()
        {
            self.disable();
        }
    }
}

fn valid_aot_archive(path: &Path) -> bool {
    // GenericCDSFileMapHeader in HotSpot's cds.h. The JVM checks the full archive when it loads it.
    const STATIC_CDS_MAGIC: u32 = 0xf00baba2;
    const MIN_CDS_HEADER_VERSION: u32 = 13;
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut header = [0; 24];
    if file.read_exact(&mut header).is_err() {
        return false;
    }
    let field = |offset| u32::from_le_bytes(header[offset..offset + 4].try_into().unwrap());
    let header_size = field(12) as u64;
    field(0) == STATIC_CDS_MAGIC
        && field(8) >= MIN_CDS_HEADER_VERSION
        && field(16) == 0
        && field(20) == 0
        && header_size >= header.len() as u64
        && file
            .metadata()
            .is_ok_and(|metadata| metadata.is_file() && metadata.len() > header_size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aot_probe_requires_both_flags_and_java_25() {
        let flags = b"ccstr AOTCache = {product}\nccstr AOTCacheOutput = {product}\nbool VerifySharedSpaces = false";
        assert!(aot_flags_available(flags, b"openjdk version \"25.0.5\""));
        assert!(!aot_flags_available(flags, b"openjdk version \"24.0.2\""));
        assert!(!aot_flags_available(
            b"ccstr AOTCache =",
            b"openjdk version \"25\""
        ));
    }

    #[test]
    fn disabled_mods_are_excluded_and_active_mod_replacements_change_the_input() {
        let root = tempfile::tempdir().unwrap();
        let mods = root.path();
        fs::write(mods.join("disabled.jar.disabled"), b"disabled").unwrap();
        let jar = mods.join("enabled.jar");
        fs::write(&jar, b"first").unwrap();
        let first = active_mods(mods).unwrap();
        assert_eq!(
            first
                .iter()
                .map(|entry| entry.0.as_str())
                .collect::<Vec<_>>(),
            ["enabled.jar"]
        );
        fs::write(&jar, b"updated").unwrap();
        assert_ne!(first, active_mods(mods).unwrap());
    }

    #[test]
    fn training_archive_is_promoted_and_failed_fingerprint_is_disabled() {
        let directory = tempfile::tempdir().unwrap();
        let cache = AotCache::prepare(directory.path(), "example").unwrap();
        assert!(cache.argument().starts_with("-XX:AOTCacheOutput="));
        let output = cache.training.as_ref().unwrap().path().join("game.aot");
        let mut archive = [0; 64];
        archive[..4].copy_from_slice(&0xf00baba2u32.to_le_bytes());
        archive[8..12].copy_from_slice(&19u32.to_le_bytes());
        archive[12..16].copy_from_slice(&24u32.to_le_bytes());
        fs::write(&output, archive).unwrap();
        cache.promote_training_archive();
        let loaded = AotCache::prepare(directory.path(), "example").unwrap();
        assert!(loaded.argument().starts_with("-XX:AOTCache="));
        let mut command = Command::new("javaw.exe");
        loaded.configure(&mut command);
        assert!(command.get_args().any(|arg| arg == VERIFY_SHARED_SPACES));
        loaded.disable();
        assert!(!loaded.archive.exists());
        assert!(AotCache::prepare(directory.path(), "example").is_none());
        assert!(AotCache::prepare(directory.path(), "changed").is_some());
    }

    #[test]
    fn corrupt_local_cache_is_removed_and_disabled() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("cache/aot");
        fs::create_dir_all(&root).unwrap();
        let archive = root.join("corrupt.aot");
        fs::write(&archive, b"interrupted write").unwrap();
        assert!(AotCache::prepare(directory.path(), "corrupt").is_none());
        assert!(!archive.exists());
        assert!(root.join("corrupt.failed").is_file());
    }
}
