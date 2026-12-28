use crate::*;
use ed25519_dalek::{Signature, VerifyingKey};
use reqwest::blocking::{Client, RequestBuilder, Response};
use reqwest::header::{HeaderValue, ACCEPT, ETAG, IF_NONE_MATCH, LOCATION, USER_AGENT};
use reqwest::StatusCode;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::{Condvar, MutexGuard, OnceLock};
use std::time::Instant;

const DISTRIBUTION_REPOSITORY: &str = "nobabo/Egoverse-Launcher";
const DISTRIBUTION_RELEASES_API: &str =
    "https://api.github.com/repos/nobabo/Egoverse-Launcher/releases?per_page=100";
const DISTRIBUTION_MANIFEST_ASSET: &str = "distribution.json";
const DISTRIBUTION_SIGNATURE_ASSET: &str = "distribution.json.sig";
const DISTRIBUTION_SIGNATURE_DOMAIN: &str = "egoverse-distribution-v2";
const DISTRIBUTION_USER_AGENT: &str = "egoverse-launcher-distribution-v2";
const MAX_RELEASES_RESPONSE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_MANIFEST_BYTES: u64 = 8 * 1024 * 1024;
const MAX_SIGNATURE_BYTES: u64 = 16 * 1024;
const MAX_DISTRIBUTION_REDIRECTS: usize = 8;
// Launch reuses an answer up to the maximum age, and refreshes it in the background once it
// is no longer fresh.
const RELEASE_CHECK_FRESH_AGE: Duration = Duration::from_secs(60);
const RELEASE_CHECK_MAX_AGE: Duration = Duration::from_secs(10 * 60);
const CACHED_LAUNCH_WAIT: Duration = Duration::from_secs(2);
// Longer than the deadline of the check itself, which reports the real error.
const NEW_INSTALL_WAIT: Duration = Duration::from_secs(35);
const MAX_SAFE_SEQUENCE: u64 = 9_007_199_254_740_991;
const PINNED_DISTRIBUTION_KEYS: &str = include_str!("../../config/distribution.public-keys.json");

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SignatureSidecar {
    #[serde(rename = "schemaVersion")]
    schema_version: u64,
    algorithm: String,
    #[serde(rename = "keyId")]
    key_id: String,
    #[serde(rename = "manifestSha256")]
    manifest_sha256: String,
    signature: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PublicKeyConfig {
    #[serde(rename = "schemaVersion")]
    schema_version: u64,
    keys: Vec<PublicKeyEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PublicKeyEntry {
    #[serde(rename = "keyId")]
    key_id: String,
    #[serde(rename = "publicKey")]
    public_key: String,
}

#[derive(Clone, Debug)]
struct ReleaseCandidate {
    tag: String,
    manifest_url: String,
    signature_url: String,
}

#[derive(Clone, Debug)]
struct VerifiedManifest {
    manifest: Arc<Value>,
    manifest_bytes: Vec<u8>,
    signature_bytes: Vec<u8>,
    manifest_sha256: String,
    key_id: String,
    release_tag: String,
    sequence: u64,
}

pub(crate) struct DistributionManifests {
    pub(crate) selected: Arc<Value>,
    pub(crate) previous: Option<Arc<Value>>,
}

#[derive(Default)]
struct ReleaseCheck {
    newer: Option<VerifiedManifest>,
    etag: Option<HeaderValue>,
}

struct CompletedReleaseCheck {
    completed_at: Instant,
    minimum_sequence: u64,
    cached_digest: Option<String>,
    result: Result<ReleaseCheck, String>,
}

impl CompletedReleaseCheck {
    fn new(outcome: Result<(u64, Option<String>, ReleaseCheck), String>) -> Self {
        let (minimum_sequence, cached_digest, result) = match outcome {
            Ok((minimum_sequence, cached_digest, check)) => {
                (minimum_sequence, cached_digest, Ok(check))
            }
            Err(error) => (0, None, Err(error)),
        };
        Self {
            completed_at: Instant::now(),
            minimum_sequence,
            cached_digest,
            result,
        }
    }

    fn is_usable(
        &self,
        minimum_sequence: u64,
        cached_digest: Option<&str>,
        requested_at: Instant,
        now: Instant,
    ) -> bool {
        match &self.result {
            // An older failure must not hide a connection that has recovered.
            Err(_) => self.completed_at >= requested_at,
            // A verified newer manifest does not expire. Only "nothing newer" goes stale.
            Ok(check) => {
                self.minimum_sequence == minimum_sequence
                    && self.cached_digest.as_deref() == cached_digest
                    && (check.newer.is_some()
                        || now.saturating_duration_since(self.completed_at)
                            <= RELEASE_CHECK_MAX_AGE)
            }
        }
    }
}

struct ReleaseCheckState {
    etag: Option<(String, HeaderValue)>,
    running: bool,
    completed: Option<CompletedReleaseCheck>,
}

impl ReleaseCheckState {
    const fn new() -> Self {
        Self {
            etag: None,
            running: false,
            completed: None,
        }
    }

    fn etag_for(&self, current: Option<&VerifiedManifest>) -> Option<&HeaderValue> {
        let current = current?;
        self.etag
            .as_ref()
            .filter(|(digest, _)| digest == &current.manifest_sha256)
            .map(|(_, etag)| etag)
    }

    fn take_usable(
        &mut self,
        minimum_sequence: u64,
        cached_digest: Option<&str>,
        requested_at: Instant,
        now: Instant,
    ) -> Option<CompletedReleaseCheck> {
        self.completed
            .take_if(|check| check.is_usable(minimum_sequence, cached_digest, requested_at, now))
    }
}

// The lock is never held during a request, so a launch can stop waiting for a slow one.
struct ReleaseChecks {
    state: Mutex<ReleaseCheckState>,
    finished: Condvar,
}

static RELEASE_CHECKS: ReleaseChecks = ReleaseChecks {
    state: Mutex::new(ReleaseCheckState::new()),
    finished: Condvar::new(),
};

fn lock_release_checks(
    checks: &ReleaseChecks,
) -> Result<MutexGuard<'_, ReleaseCheckState>, String> {
    checks
        .state
        .lock()
        .map_err(|_| "배포 갱신 잠금이 손상되었습니다.".to_string())
}

fn is_lower_hex_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .as_bytes()
            .iter()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte))
}

fn is_production_release_tag(value: &str) -> bool {
    let mut parts = value.split('.');
    let valid_part = |part: &str| {
        !part.is_empty()
            && part.as_bytes().iter().all(u8::is_ascii_digit)
            && (part == "0" || !part.starts_with('0'))
    };

    parts.next().is_some_and(valid_part)
        && parts.next().is_some_and(valid_part)
        && parts.next().is_some_and(valid_part)
        && parts.next().is_none()
}

fn descriptor_sha256_and_size(descriptor: &Value, label: &str) -> Result<(), String> {
    let sha256 = descriptor
        .get("sha256")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{label}에 sha256이 없습니다."))?;
    if !is_lower_hex_sha256(sha256) {
        return Err(format!("{label}의 sha256 형식이 올바르지 않습니다."));
    }

    if descriptor.get("size").and_then(Value::as_u64).unwrap_or(0) == 0 {
        return Err(format!("{label}의 size는 양의 정수여야 합니다."));
    }

    Ok(())
}

fn validate_relative_manifest_path(path: &str) -> bool {
    path.split('/').all(safe_path_component)
}

fn path_token<'a>(parent: &'a Value, field: &str) -> Result<&'a str, String> {
    let value = descriptor_string(parent, field)?;
    if safe_path_component(value) {
        Ok(value)
    } else {
        Err(format!("{field} 경로 값이 안전하지 않습니다."))
    }
}

pub(crate) fn validate_distribution_manifest(
    manifest: &Value,
    expected_release_tag: &str,
) -> Result<(), String> {
    if manifest.get("schemaVersion").and_then(Value::as_u64) != Some(2) {
        return Err("배포 manifest의 schemaVersion은 2여야 합니다.".to_string());
    }

    let sequence = manifest
        .get("sequence")
        .and_then(Value::as_u64)
        .filter(|value| (1..=MAX_SAFE_SEQUENCE).contains(value))
        .ok_or_else(|| "배포 manifest의 sequence가 올바르지 않습니다.".to_string())?;
    if sequence == 0 {
        return Err("배포 manifest의 sequence는 양수여야 합니다.".to_string());
    }

    let release_tag = manifest
        .get("releaseTag")
        .and_then(Value::as_str)
        .ok_or_else(|| "배포 manifest에 releaseTag가 없습니다.".to_string())?;
    if !is_production_release_tag(release_tag) || release_tag != expected_release_tag {
        return Err(
            "배포 manifest의 releaseTag가 GitHub release tag와 일치하지 않습니다.".to_string(),
        );
    }

    let channels = manifest
        .get("channels")
        .and_then(Value::as_object)
        .ok_or("배포 채널 정보가 없습니다.")?;
    if !channels.get("stable").is_some_and(Value::is_object) {
        return Err("배포 manifest에 stable 채널이 없습니다.".into());
    }
    for (name, channel) in channels {
        if !channel.is_null() {
            validate_channel(channel).map_err(|error| format!("{name} 채널: {error}"))?;
        }
    }
    Ok(())
}

fn validate_channel(channel: &Value) -> Result<(), String> {
    path_token(channel, "version")?;
    let runtime = channel
        .get("runtime")
        .ok_or("배포 채널에 runtime이 없습니다.")?;
    path_token(runtime, "id")?;
    path_token(runtime, "version")?;
    validate_download_url(descriptor_string(runtime, "url")?)?;
    descriptor_sha256_and_size(runtime, "runtime")?;
    let executable_sha256 = runtime
        .get("executableSha256")
        .and_then(Value::as_str)
        .ok_or_else(|| "runtime에 executableSha256이 없습니다.".to_string())?;
    if !is_lower_hex_sha256(executable_sha256)
        || runtime
            .get("executableSize")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            == 0
    {
        return Err("runtime 실행 파일의 size 또는 sha256이 올바르지 않습니다.".to_string());
    }
    let executable_path = runtime
        .get("executablePath")
        .and_then(Value::as_str)
        .ok_or_else(|| "runtime에 executablePath가 없습니다.".to_string())?;
    let managed_files = runtime
        .get("managedFiles")
        .and_then(Value::as_array)
        .filter(|files| !files.is_empty())
        .ok_or_else(|| "runtime 실행 파일 inventory가 비어 있습니다.".to_string())?;
    let mut runtime_paths = HashSet::new();
    let mut executable_is_pinned = false;
    for (index, file) in managed_files.iter().enumerate() {
        descriptor_sha256_and_size(file, &format!("runtime.managedFiles[{index}]"))?;
        let path = file
            .get("path")
            .and_then(Value::as_str)
            .filter(|path| validate_relative_manifest_path(path))
            .ok_or_else(|| format!("runtime.managedFiles[{index}] path가 안전하지 않습니다."))?;
        // The signed inventory covers every runtime file, including data files.
        if !runtime_paths.insert(path.to_ascii_lowercase()) {
            return Err(format!("runtime managed file path가 중복됩니다: {path}"));
        }
        if path == executable_path {
            executable_is_pinned = file.get("sha256").and_then(Value::as_str)
                == Some(executable_sha256)
                && file.get("size").and_then(Value::as_u64)
                    == runtime.get("executableSize").and_then(Value::as_u64);
        }
    }
    if !executable_is_pinned {
        return Err("runtime 기본 실행 파일이 managedFiles와 일치하지 않습니다.".to_string());
    }

    let client_bundle = channel
        .get("clientBundle")
        .and_then(Value::as_object)
        .ok_or_else(|| "배포 manifest 채널에 clientBundle이 없습니다.".to_string())?;
    if client_bundle.get("sourceType").and_then(Value::as_str) == Some("fabricRemote") {
        path_token(&channel["clientBundle"], "loaderVersion")?;
        path_token(&channel["clientBundle"]["lock"], "minecraftVersion")?;
        let lock = client_bundle
            .get("lock")
            .and_then(Value::as_object)
            .ok_or_else(|| {
                "fabricRemote clientBundle에 서명 대상 artifact lock이 없습니다.".to_string()
            })?;
        if lock.get("schemaVersion").and_then(Value::as_u64) != Some(1)
            || lock
                .get("minecraftVersion")
                .and_then(Value::as_str)
                .is_none()
            || lock.get("loaderVersion").and_then(Value::as_str)
                != client_bundle.get("loaderVersion").and_then(Value::as_str)
        {
            return Err("fabricRemote artifact lock의 버전 계약이 올바르지 않습니다.".to_string());
        }
        for metadata_name in ["versionMetadata", "fabricProfile"] {
            let metadata = lock.get(metadata_name).ok_or_else(|| {
                format!("fabricRemote artifact lock에 {metadata_name}가 없습니다.")
            })?;
            descriptor_sha256_and_size(metadata, &format!("clientBundle.lock.{metadata_name}"))?;
            let url = metadata
                .get("url")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("clientBundle.lock.{metadata_name}에 URL이 없습니다."))?;
            validate_download_url(url)?;
        }
        let artifacts = lock
            .get("artifacts")
            .and_then(Value::as_array)
            .filter(|items| !items.is_empty())
            .ok_or_else(|| "fabricRemote artifact lock이 비어 있습니다.".to_string())?;
        let mut artifact_paths = HashSet::new();
        for (index, artifact) in artifacts.iter().enumerate() {
            descriptor_sha256_and_size(artifact, &format!("clientBundle.lock.artifacts[{index}]"))?;
            let path = artifact
                .get("path")
                .and_then(Value::as_str)
                .filter(|path| validate_relative_manifest_path(path))
                .ok_or_else(|| {
                    format!("clientBundle.lock.artifacts[{index}] path가 안전하지 않습니다.")
                })?;
            if !artifact_paths.insert(path.to_ascii_lowercase()) {
                return Err(format!(
                    "fabricRemote artifact lock path가 중복됩니다: {path}"
                ));
            }
            let url = artifact
                .get("url")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("clientBundle.lock.artifacts[{index}] URL이 없습니다."))?;
            validate_download_url(url)?;
            if !matches!(
                artifact.get("kind").and_then(Value::as_str),
                Some("library" | "native-archive" | "client")
            ) {
                return Err(format!(
                    "clientBundle.lock.artifacts[{index}] kind가 올바르지 않습니다."
                ));
            }
        }
    } else {
        return Err("서명된 Fabric artifact lock이 있는 클라이언트만 지원합니다.".into());
    }

    let archives = channel
        .get("releaseArchives")
        .and_then(Value::as_object)
        .ok_or_else(|| "배포 manifest 채널에 releaseArchives가 없습니다.".to_string())?;
    if archives.is_empty() {
        return Err("배포 manifest의 releaseArchives가 비어 있습니다.".to_string());
    }
    for (name, descriptor) in archives {
        descriptor_sha256_and_size(descriptor, &format!("releaseArchives.{name}"))?;
        validate_download_url(descriptor_string(descriptor, "url")?)?;
        for field in ["fileName", "version"] {
            if descriptor.get(field).is_some() {
                path_token(descriptor, field)?;
            }
        }
    }

    let files = channel
        .get("modpackManifest")
        .and_then(|value| value.get("files"))
        .and_then(Value::as_array)
        .ok_or_else(|| "배포 manifest에 modpackManifest.files가 없습니다.".to_string())?;
    let mut paths = HashSet::new();
    let mut case_folded_paths = HashSet::new();
    for (index, file) in files.iter().enumerate() {
        let path = file
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("modpackManifest.files[{index}]에 path가 없습니다."))?;
        if !validate_relative_manifest_path(path) {
            return Err(format!(
                "modpackManifest.files[{index}]의 path가 안전하지 않습니다."
            ));
        }
        if !paths.insert(path.to_string()) || !case_folded_paths.insert(path.to_ascii_lowercase()) {
            return Err(format!(
                "modpackManifest.files에 중복 또는 대소문자 충돌 path가 있습니다: {path}"
            ));
        }
        descriptor_sha256_and_size(file, &format!("modpackManifest.files[{index}]"))?;
        if file.get("kind").and_then(Value::as_str) == Some("mod")
            && file.get("required").and_then(Value::as_bool).is_none()
        {
            return Err(format!(
                "modpackManifest.files[{index}].required는 boolean이어야 합니다."
            ));
        }
    }

    Ok(())
}

fn pinned_public_keys() -> Result<HashMap<String, VerifyingKey>, String> {
    let config: PublicKeyConfig = serde_json::from_str(PINNED_DISTRIBUTION_KEYS)
        .map_err(|error| format!("내장 배포 공개키 설정을 읽지 못했습니다: {error}"))?;
    if config.schema_version != 1 {
        return Err("내장 배포 공개키 schemaVersion은 1이어야 합니다.".to_string());
    }
    if config.keys.is_empty() || config.keys.len() > 2 {
        return Err(
            "내장 배포 공개키는 current/next 중 하나 이상, 최대 두 개여야 합니다.".to_string(),
        );
    }

    let mut result = HashMap::new();
    for entry in config.keys {
        if entry.key_id.trim().is_empty() || result.contains_key(&entry.key_id) {
            return Err("내장 배포 공개키 keyId가 비어 있거나 중복됩니다.".to_string());
        }
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(entry.public_key.as_bytes())
            .map_err(|_| {
                format!(
                    "내장 배포 공개키의 base64가 올바르지 않습니다: {}",
                    entry.key_id
                )
            })?;
        let key_bytes: [u8; 32] = decoded
            .try_into()
            .map_err(|_| format!("내장 배포 공개키는 32바이트여야 합니다: {}", entry.key_id))?;
        let key = VerifyingKey::from_bytes(&key_bytes)
            .map_err(|_| format!("내장 배포 공개키가 올바르지 않습니다: {}", entry.key_id))?;
        if key.is_weak() {
            return Err(format!(
                "내장 배포 공개키가 weak key입니다: {}",
                entry.key_id
            ));
        }
        result.insert(entry.key_id, key);
    }
    Ok(result)
}

fn verify_manifest_bytes(
    manifest_bytes: Vec<u8>,
    signature_bytes: Vec<u8>,
    release_tag: &str,
    keys: &HashMap<String, VerifyingKey>,
) -> Result<VerifiedManifest, String> {
    std::str::from_utf8(&manifest_bytes)
        .map_err(|_| "배포 manifest는 유효한 UTF-8이어야 합니다.".to_string())?;
    let sidecar: SignatureSidecar = serde_json::from_slice(&signature_bytes)
        .map_err(|error| format!("배포 signature sidecar를 읽지 못했습니다: {error}"))?;
    if sidecar.schema_version != 1 || sidecar.algorithm != "Ed25519" {
        return Err("배포 signature sidecar 계약이 올바르지 않습니다.".to_string());
    }
    if !is_lower_hex_sha256(&sidecar.manifest_sha256) {
        return Err(
            "배포 signature sidecar의 manifestSha256 형식이 올바르지 않습니다.".to_string(),
        );
    }

    let actual_digest = format!("{:x}", Sha256::digest(&manifest_bytes));
    if actual_digest != sidecar.manifest_sha256 {
        return Err("배포 manifest digest가 signature sidecar와 일치하지 않습니다.".to_string());
    }

    let public_key = keys
        .get(&sidecar.key_id)
        .ok_or_else(|| format!("알 수 없는 배포 서명 keyId입니다: {}", sidecar.key_id))?;
    let signature_bytes_decoded = base64::engine::general_purpose::STANDARD
        .decode(sidecar.signature.as_bytes())
        .map_err(|_| "배포 signature의 base64가 올바르지 않습니다.".to_string())?;
    let signature = Signature::from_slice(&signature_bytes_decoded)
        .map_err(|_| "배포 signature는 64바이트여야 합니다.".to_string())?;
    let signature_input = format!(
        "{DISTRIBUTION_SIGNATURE_DOMAIN}\n{}\n{}\n",
        sidecar.key_id, sidecar.manifest_sha256
    );
    public_key
        .verify_strict(signature_input.as_bytes(), &signature)
        .map_err(|_| "배포 manifest Ed25519 서명 검증에 실패했습니다.".to_string())?;

    let manifest: Value = serde_json::from_slice(&manifest_bytes)
        .map_err(|error| format!("서명된 배포 manifest JSON을 읽지 못했습니다: {error}"))?;
    validate_distribution_manifest(&manifest, release_tag)?;
    let sequence = manifest
        .get("sequence")
        .and_then(Value::as_u64)
        .ok_or_else(|| "검증된 배포 manifest에 sequence가 없습니다.".to_string())?;

    Ok(VerifiedManifest {
        manifest: Arc::new(manifest),
        manifest_bytes,
        signature_bytes,
        manifest_sha256: actual_digest,
        key_id: sidecar.key_id,
        release_tag: release_tag.to_string(),
        sequence,
    })
}

fn validate_distribution_request_url(url: &Url) -> Result<(), String> {
    const HOSTS: &[&str] = &[
        "api.github.com",
        "github.com",
        "objects.githubusercontent.com",
        "release-assets.githubusercontent.com",
        "github-releases.githubusercontent.com",
    ];
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port_or_known_default() != Some(443)
        || !url.host_str().is_some_and(|host| {
            HOSTS
                .iter()
                .any(|allowed| host.eq_ignore_ascii_case(allowed))
        })
    {
        return Err("배포 메타데이터 URL이 허용된 HTTPS GitHub 경계 밖입니다.".to_string());
    }
    Ok(())
}

fn distribution_client() -> Result<&'static Client, String> {
    static CLIENT: OnceLock<Result<Client, String>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            Client::builder()
                .connect_timeout(Duration::from_secs(5))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|error| error.to_string())
        })
        .as_ref()
        .map_err(Clone::clone)
}

fn request_distribution(
    url: &str,
    client: &Client,
    deadline: Instant,
    etag: Option<&HeaderValue>,
) -> Result<Response, String> {
    request_distribution_with(url, client, deadline, etag, |request| {
        request
            .send()
            .map_err(|error| format!("배포 메타데이터 요청에 실패했습니다: {error}"))
    })
}

fn request_distribution_with(
    url: &str,
    client: &Client,
    deadline: Instant,
    etag: Option<&HeaderValue>,
    mut send: impl FnMut(RequestBuilder) -> Result<Response, String>,
) -> Result<Response, String> {
    let mut current =
        Url::parse(url).map_err(|_| "배포 메타데이터 URL 형식이 올바르지 않습니다.".to_string())?;
    for redirect_count in 0..=MAX_DISTRIBUTION_REDIRECTS {
        validate_distribution_request_url(&current)?;
        let remaining = remaining_distribution_time(deadline)?;
        let mut request = client
            .get(current.clone())
            .timeout(remaining)
            .header(USER_AGENT, DISTRIBUTION_USER_AGENT)
            .header(ACCEPT, "application/vnd.github+json");
        let request_etag =
            etag.filter(|_| redirect_count == 0 && current.as_str() == DISTRIBUTION_RELEASES_API);
        if let Some(etag) = request_etag {
            request = request.header(IF_NONE_MATCH, etag.clone());
        }
        let response = send(request)?;
        if response.status() == StatusCode::NOT_MODIFIED {
            return if request_etag.is_some() {
                Ok(response)
            } else {
                Err("조건부 요청 없이 배포 메타데이터가 HTTP 304를 반환했습니다.".to_string())
            };
        }
        if response.status().is_redirection() {
            if redirect_count == MAX_DISTRIBUTION_REDIRECTS {
                return Err("배포 메타데이터 redirect 횟수가 제한을 초과했습니다.".to_string());
            }
            let location = response
                .headers()
                .get(LOCATION)
                .and_then(|value| value.to_str().ok())
                .ok_or_else(|| "배포 메타데이터 redirect에 Location이 없습니다.".to_string())?;
            current = current
                .join(location)
                .map_err(|_| "배포 메타데이터 redirect URL이 올바르지 않습니다.".to_string())?;
            continue;
        }
        if !response.status().is_success() {
            return Err(format!(
                "배포 메타데이터 요청이 HTTP {}로 실패했습니다.",
                response.status().as_u16()
            ));
        }
        return Ok(response);
    }
    Err("배포 메타데이터 redirect 처리에 실패했습니다.".to_string())
}

fn read_distribution_bytes(response: Response, maximum_size: u64) -> Result<Vec<u8>, String> {
    if response
        .content_length()
        .is_some_and(|size| size > maximum_size)
    {
        return Err("배포 메타데이터 응답 크기가 제한을 초과했습니다.".to_string());
    }
    let mut bytes = Vec::new();
    response
        .take(maximum_size.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| format!("배포 메타데이터 응답을 읽지 못했습니다: {error}"))?;
    if bytes.len() as u64 > maximum_size {
        return Err("배포 메타데이터 응답 크기가 제한을 초과했습니다.".to_string());
    }
    Ok(bytes)
}

fn fetch_distribution_bytes(
    url: &str,
    maximum_size: u64,
    client: &Client,
    deadline: Instant,
) -> Result<Vec<u8>, String> {
    read_distribution_bytes(
        request_distribution(url, client, deadline, None)?,
        maximum_size,
    )
}

fn is_single_etag(value: &HeaderValue) -> bool {
    value.to_str().is_ok_and(|value| {
        value
            .strip_prefix("W/")
            .unwrap_or(value)
            .strip_prefix('"')
            .and_then(|tag| tag.strip_suffix('"'))
            .is_some_and(|tag| {
                tag.bytes()
                    .all(|byte| byte == b'!' || (b'#'..=b'~').contains(&byte))
            })
    })
}

fn release_candidates(releases_bytes: &[u8]) -> Result<Vec<ReleaseCandidate>, String> {
    let releases: Value = serde_json::from_slice(releases_bytes)
        .map_err(|error| format!("GitHub release 목록을 읽지 못했습니다: {error}"))?;
    let releases = releases
        .as_array()
        .ok_or_else(|| "GitHub release 목록은 배열이어야 합니다.".to_string())?;
    let mut candidates = Vec::new();

    for release in releases {
        if release.get("draft").and_then(Value::as_bool) != Some(false)
            || release.get("prerelease").and_then(Value::as_bool) != Some(false)
            || release.get("immutable").and_then(Value::as_bool) != Some(true)
        {
            continue;
        }
        let Some(tag) = release.get("tag_name").and_then(Value::as_str) else {
            continue;
        };
        if !is_production_release_tag(tag) {
            continue;
        }
        let Some(assets) = release.get("assets").and_then(Value::as_array) else {
            continue;
        };
        let mut manifest_url = None;
        let mut signature_url = None;
        let mut duplicate = false;
        for asset in assets {
            let Some(name) = asset.get("name").and_then(Value::as_str) else {
                continue;
            };
            let Some(url) = asset.get("browser_download_url").and_then(Value::as_str) else {
                continue;
            };
            match name {
                DISTRIBUTION_MANIFEST_ASSET if manifest_url.replace(url.to_string()).is_some() => {
                    duplicate = true;
                }
                DISTRIBUTION_SIGNATURE_ASSET
                    if signature_url.replace(url.to_string()).is_some() =>
                {
                    duplicate = true;
                }
                DISTRIBUTION_MANIFEST_ASSET => manifest_url = Some(url.to_string()),
                DISTRIBUTION_SIGNATURE_ASSET => signature_url = Some(url.to_string()),
                _ => {}
            }
        }
        if !duplicate {
            if let (Some(manifest_url), Some(signature_url)) = (manifest_url, signature_url) {
                candidates.push(ReleaseCandidate {
                    tag: tag.to_string(),
                    manifest_url,
                    signature_url,
                });
            }
        }
    }

    Ok(candidates)
}

fn distribution_cache_root() -> PathBuf {
    storage_root_path().join("config").join("distribution-v2")
}

fn sequence_floor_path(root: &Path, copy: &str) -> PathBuf {
    root.join(format!("sequence-floor-{copy}.json"))
}

fn read_sequence_floor(root: &Path) -> u64 {
    [
        sequence_floor_path(root, "a"),
        sequence_floor_path(root, "b"),
    ]
    .iter()
    .filter_map(|path| read_json_file(path).ok())
    .filter_map(|value| value.get("sequence").and_then(Value::as_u64))
    .max()
    .unwrap_or(0)
}

fn cached_verified_manifest(
    root: &Path,
    keys: &HashMap<String, VerifyingKey>,
) -> Result<VerifiedManifest, String> {
    let pointer = read_json_file(&root.join("current.json"))?;
    let digest = pointer
        .get("manifestSha256")
        .and_then(Value::as_str)
        .filter(|value| is_lower_hex_sha256(value))
        .ok_or_else(|| "배포 캐시 pointer의 digest가 올바르지 않습니다.".to_string())?;
    let release_tag = pointer
        .get("releaseTag")
        .and_then(Value::as_str)
        .ok_or_else(|| "배포 캐시 pointer에 releaseTag가 없습니다.".to_string())?;
    let generation = root.join("generations").join(digest);
    let manifest_bytes = fs::read(generation.join(DISTRIBUTION_MANIFEST_ASSET))
        .map_err(|error| format!("캐시된 배포 manifest를 읽지 못했습니다: {error}"))?;
    let signature_bytes = fs::read(generation.join(DISTRIBUTION_SIGNATURE_ASSET))
        .map_err(|error| format!("캐시된 배포 signature를 읽지 못했습니다: {error}"))?;
    let verified = verify_manifest_bytes(manifest_bytes, signature_bytes, release_tag, keys)?;
    if verified.manifest_sha256 != digest || verified.sequence < read_sequence_floor(root) {
        return Err(
            "캐시된 배포 manifest가 sequence floor보다 오래되었거나 digest가 다릅니다.".to_string(),
        );
    }
    Ok(verified)
}

fn write_new_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| io_error("배포 캐시 파일을 만들지 못했습니다", path, error))?;
    file.write_all(bytes)
        .map_err(|error| io_error("배포 캐시 파일을 쓰지 못했습니다", path, error))?;
    file.sync_all()
        .map_err(|error| io_error("배포 캐시 파일을 동기화하지 못했습니다", path, error))
}

fn cache_verified_manifest(root: &Path, verified: &VerifiedManifest) -> Result<(), String> {
    let generations = root.join("generations");
    ensure_local_path(&generations)?;
    fs::create_dir_all(&generations)
        .map_err(|error| io_error("배포 캐시 폴더를 만들지 못했습니다", &generations, error))?;
    let generation = generations.join(&verified.manifest_sha256);

    if !generation.exists() {
        let temporary = generations.join(format!(".tmp-{}-{}", std::process::id(), now_ms()));
        fs::create_dir(&temporary).map_err(|error| {
            io_error("배포 임시 캐시 폴더를 만들지 못했습니다", &temporary, error)
        })?;
        let write_result = (|| {
            write_new_file(
                &temporary.join(DISTRIBUTION_MANIFEST_ASSET),
                &verified.manifest_bytes,
            )?;
            write_new_file(
                &temporary.join(DISTRIBUTION_SIGNATURE_ASSET),
                &verified.signature_bytes,
            )?;
            fs::rename(&temporary, &generation).map_err(|error| {
                contextual_error(
                    "배포 검증 캐시 세대를 원자적으로 적용하지 못했습니다",
                    error,
                )
            })
        })();
        if write_result.is_err() {
            let _ = fs::remove_dir_all(&temporary);
        }
        write_result?;
    }

    let pointer = json!({
        "schemaVersion": 1,
        "repository": DISTRIBUTION_REPOSITORY,
        "releaseTag": verified.release_tag,
        "sequence": verified.sequence,
        "manifestSha256": verified.manifest_sha256,
        "keyId": verified.key_id
    });
    write_json_state_atomic(&root.join("current.json"), &pointer, "배포 캐시 pointer")?;
    let floor = json!({ "schemaVersion": 1, "sequence": verified.sequence });
    write_json_state_atomic(
        &sequence_floor_path(root, "a"),
        &floor,
        "배포 sequence floor A",
    )?;
    write_json_state_atomic(
        &sequence_floor_path(root, "b"),
        &floor,
        "배포 sequence floor B",
    )?;
    Ok(())
}

fn remaining_distribution_time(deadline: Instant) -> Result<Duration, String> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|remaining| !remaining.is_zero())
        .ok_or_else(|| "배포 업데이트 확인 제한 시간을 초과했습니다.".to_string())
}

fn candidate_cache_path(root: &Path, candidate: &ReleaseCandidate) -> PathBuf {
    let identity = json!([
        candidate.tag,
        candidate.manifest_url,
        candidate.signature_url
    ])
    .to_string();
    root.join(format!("{:x}.json", Sha256::digest(identity.as_bytes())))
}

fn read_candidate_cache(
    root: &Path,
    candidate: &ReleaseCandidate,
    keys: &HashMap<String, VerifyingKey>,
) -> Result<VerifiedManifest, String> {
    let file =
        File::open(candidate_cache_path(root, candidate)).map_err(|error| error.to_string())?;
    let limit = (MAX_MANIFEST_BYTES + MAX_SIGNATURE_BYTES) * 2;
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > limit {
        return Err("배포 후보 캐시가 너무 큽니다.".to_string());
    }
    let value: Value = serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
    let decode = |field: &str| -> Result<Vec<u8>, String> {
        base64::engine::general_purpose::STANDARD
            .decode(
                value
                    .get(field)
                    .and_then(Value::as_str)
                    .ok_or_else(|| "배포 후보 캐시가 손상되었습니다.".to_string())?,
            )
            .map_err(|error| error.to_string())
    };
    // A local cache is never trusted without rechecking its pinned signature and tag.
    verify_manifest_bytes(
        decode("manifest")?,
        decode("signature")?,
        &candidate.tag,
        keys,
    )
}

fn write_candidate_cache(
    root: &Path,
    candidate: &ReleaseCandidate,
    verified: &VerifiedManifest,
) -> Result<(), String> {
    write_json_state_atomic(
        &candidate_cache_path(root, candidate),
        &json!({
            "manifest": base64::engine::general_purpose::STANDARD.encode(&verified.manifest_bytes),
            "signature": base64::engine::general_purpose::STANDARD.encode(&verified.signature_bytes)
        }),
        "배포 후보 캐시",
    )
}

fn fetch_highest_verified_manifest(
    root: &Path,
    keys: &HashMap<String, VerifyingKey>,
    minimum_sequence: u64,
    current: Option<&VerifiedManifest>,
    etag: Option<&HeaderValue>,
) -> Result<ReleaseCheck, String> {
    let deadline = Instant::now() + Duration::from_secs(if current.is_some() { 12 } else { 30 });
    let client = distribution_client()?;
    let response = request_distribution(DISTRIBUTION_RELEASES_API, client, deadline, etag)?;
    if response.status() == StatusCode::NOT_MODIFIED {
        return Ok(ReleaseCheck::default());
    }
    let etag = if response.url().as_str() == DISTRIBUTION_RELEASES_API {
        response
            .headers()
            .get(ETAG)
            .filter(|value| is_single_etag(value))
            .cloned()
    } else {
        None
    };
    let releases_bytes = read_distribution_bytes(response, MAX_RELEASES_RESPONSE_BYTES)?;
    let candidates = release_candidates(&releases_bytes)?;
    let root = root.join("candidates");
    let mut highest: Option<VerifiedManifest> = None;
    let mut errors = Vec::new();
    let mut sequences = HashMap::new();
    if let Some(current) = current {
        sequences.insert(current.sequence, current.manifest_sha256.clone());
    }

    for candidate in candidates {
        if let Err(error) = remaining_distribution_time(deadline) {
            errors.push(error);
            break;
        }
        let result = (|| {
            if let Some(current) = current.filter(|current| current.release_tag == candidate.tag) {
                return Ok(current.clone());
            }
            if let Ok(cached) = read_candidate_cache(&root, &candidate, keys) {
                return Ok(cached);
            }
            let manifest_bytes = fetch_distribution_bytes(
                &candidate.manifest_url,
                MAX_MANIFEST_BYTES,
                client,
                deadline,
            )?;
            let signature_bytes = fetch_distribution_bytes(
                &candidate.signature_url,
                MAX_SIGNATURE_BYTES,
                client,
                deadline,
            )?;
            let verified =
                verify_manifest_bytes(manifest_bytes, signature_bytes, &candidate.tag, keys)?;
            if let Err(error) = write_candidate_cache(&root, &candidate, &verified) {
                eprintln!("배포 후보 캐시 저장 실패: {error}");
            }
            Ok::<_, String>(verified)
        })();
        match result {
            Ok(verified) => {
                if sequences
                    .insert(verified.sequence, verified.manifest_sha256.clone())
                    .is_some_and(|digest| digest != verified.manifest_sha256)
                {
                    return Err("동일 sequence에 서로 다른 유효 manifest가 존재합니다.".to_string());
                }
                if verified.sequence > minimum_sequence
                    && highest
                        .as_ref()
                        .is_none_or(|value| verified.sequence > value.sequence)
                {
                    highest = Some(verified);
                }
            }
            Err(error) => errors.push(format!("{}: {error}", candidate.tag)),
        }
    }
    if highest.is_some() || errors.is_empty() {
        return Ok(ReleaseCheck {
            newer: highest,
            // A partial check must retry unverified candidates on the next refresh.
            etag: etag.filter(|_| errors.is_empty()),
        });
    }
    Err(format!(
        "배포 업데이트 확인에 실패했습니다: {}",
        errors.join("; ")
    ))
}

pub(crate) fn read_cached_distribution_manifest() -> Result<Arc<Value>, String> {
    cached_position(
        &distribution_cache_root(),
        &pinned_public_keys()?,
        bundled_verified_manifest()?,
    )
    .0
    .map(|verified| verified.manifest)
    .ok_or_else(|| "저장된 배포 버전보다 이전 버전으로 실행할 수 없습니다.".to_string())
}

pub(crate) fn read_bundled_distribution_manifest() -> Result<Arc<Value>, String> {
    Ok(bundled_verified_manifest()?.manifest.clone())
}

fn bundled_verified_manifest() -> Result<&'static VerifiedManifest, String> {
    static BUNDLED: OnceLock<Result<VerifiedManifest, String>> = OnceLock::new();
    BUNDLED
        .get_or_init(|| {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct BundleHeader {
                release_tag: String,
            }
            let manifest = include_bytes!("../../config/distribution.json");
            let header: BundleHeader = serde_json::from_slice(manifest)
                .map_err(|error| format!("내장 배포 정책을 읽지 못했습니다: {error}"))?;
            verify_manifest_bytes(
                manifest.to_vec(),
                include_bytes!("../../config/distribution.json.sig").to_vec(),
                &header.release_tag,
                &pinned_public_keys()?,
            )
        })
        .as_ref()
        .map_err(Clone::clone)
}

fn cached_position(
    root: &Path,
    keys: &HashMap<String, VerifyingKey>,
    bundled: &VerifiedManifest,
) -> (Option<VerifiedManifest>, u64) {
    let floor = read_sequence_floor(root).max(bundled.sequence);
    if let Ok(cached) = cached_verified_manifest(root, keys) {
        if cached.sequence >= floor && cached.sequence > bundled.sequence {
            let sequence = cached.sequence;
            return (Some(cached), sequence);
        }
    }
    // The signed bundle is authoritative on ties and after clearing the cache.
    ((bundled.sequence >= floor).then(|| bundled.clone()), floor)
}

fn check_releases() -> Result<(u64, Option<String>, ReleaseCheck), String> {
    let root = distribution_cache_root();
    let keys = pinned_public_keys()?;
    let (cached, minimum_sequence) = cached_position(&root, &keys, bundled_verified_manifest()?);
    let etag = lock_release_checks(&RELEASE_CHECKS)?
        .etag_for(cached.as_ref())
        .cloned();
    let check = fetch_highest_verified_manifest(
        &root,
        &keys,
        minimum_sequence,
        cached.as_ref(),
        etag.as_ref(),
    )?;
    Ok((
        minimum_sequence,
        cached.map(|verified| verified.manifest_sha256),
        check,
    ))
}

fn run_release_check() {
    // A panic must still clear the running flag, or no later launch could check again.
    let outcome = std::panic::catch_unwind(check_releases)
        .unwrap_or_else(|_| Err("배포 업데이트 확인 작업이 중단되었습니다.".to_string()));
    if let Err(error) = &outcome {
        eprintln!("배포 업데이트 확인 실패: {error}");
    }
    if let Ok(mut state) = lock_release_checks(&RELEASE_CHECKS) {
        state.running = false;
        state.completed = Some(CompletedReleaseCheck::new(outcome));
    }
    RELEASE_CHECKS.finished.notify_all();
}

fn start_release_check(state: &mut ReleaseCheckState) {
    if !std::mem::replace(&mut state.running, true) {
        tauri::async_runtime::spawn_blocking(run_release_check);
    }
}

pub(crate) fn prefetch_distribution_manifest() -> Result<(), String> {
    start_release_check(&mut *lock_release_checks(&RELEASE_CHECKS)?);
    Ok(())
}

pub(crate) fn read_distribution_manifest() -> Result<DistributionManifests, String> {
    let requested_at = Instant::now();
    let root = distribution_cache_root();
    let keys = pinned_public_keys()?;
    let bundled = bundled_verified_manifest()?;
    if cfg!(debug_assertions) {
        if let Some(cached) = cached_position(&root, &keys, bundled).0 {
            return Ok(DistributionManifests {
                selected: cached.manifest.clone(),
                previous: Some(cached.manifest),
            });
        }
    }
    select_distribution_manifest(
        &RELEASE_CHECKS,
        &root,
        &keys,
        bundled,
        requested_at,
        start_release_check,
    )
}

// Launches with the verified cache instead of waiting for a slow network. The check keeps
// running, so a release it finds is applied by the next launch.
fn select_distribution_manifest(
    checks: &ReleaseChecks,
    root: &Path,
    keys: &HashMap<String, VerifyingKey>,
    bundled: &VerifiedManifest,
    requested_at: Instant,
    start_check: impl Fn(&mut ReleaseCheckState),
) -> Result<DistributionManifests, String> {
    let mut state = lock_release_checks(checks)?;
    let (cached, completed) = loop {
        // Read again after every wait, because another caller may have applied a release.
        let (cached, minimum_sequence) = cached_position(root, keys, bundled);
        let cached_digest = cached
            .as_ref()
            .map(|verified| verified.manifest_sha256.as_str());
        if let Some(completed) = state.take_usable(
            minimum_sequence,
            cached_digest,
            requested_at,
            Instant::now(),
        ) {
            break (cached, completed);
        }
        let limit = if cached.is_some() {
            CACHED_LAUNCH_WAIT
        } else {
            NEW_INSTALL_WAIT
        };
        let remaining = limit.saturating_sub(requested_at.elapsed());
        if remaining.is_zero() {
            let timeout = "배포 업데이트 확인이 늦어지고 있습니다.".to_string();
            break (cached, CompletedReleaseCheck::new(Err(timeout)));
        }
        start_check(&mut state);
        state = checks
            .finished
            .wait_timeout(state, remaining)
            .map_err(|_| "배포 갱신 잠금이 손상되었습니다.".to_string())?
            .0;
    };

    let previous = cached.as_ref().map(|verified| verified.manifest.clone());
    let completed_at = completed.completed_at;
    let selected = match completed.result {
        Ok(check) => {
            let verified = if let Some(newer) = check.newer {
                if newer.sequence <= read_sequence_floor(root).max(bundled.sequence) {
                    return Err(
                        "새 배포 manifest가 현재 sequence floor를 넘지 않습니다.".to_string()
                    );
                }
                cache_verified_manifest(root, &newer)?;
                eprintln!(
                    "서명된 immutable GitHub 배포 manifest 사용 (tag: {}, sequence: {})",
                    newer.release_tag, newer.sequence
                );
                newer
            } else {
                cached.ok_or_else(|| {
                    "서명된 배포 manifest와 유효한 캐시가 없습니다. 다운로드와 실행을 차단합니다."
                        .to_string()
                })?
            };
            if let Some(etag) = check.etag {
                state.etag = Some((verified.manifest_sha256.clone(), etag));
            }
            // Later launches can reuse this answer for the manifest that is now current.
            state.completed = Some(CompletedReleaseCheck {
                completed_at,
                minimum_sequence: verified.sequence,
                cached_digest: Some(verified.manifest_sha256),
                result: Ok(ReleaseCheck::default()),
            });
            if completed_at.elapsed() > RELEASE_CHECK_FRESH_AGE {
                start_check(&mut state);
            }
            verified.manifest
        }
        Err(update_error) => {
            let cached = cached.ok_or_else(|| format!(
                "서명된 배포 manifest를 확인하지 못했고 유효한 캐시도 없습니다. 다운로드와 실행을 차단합니다: {update_error}"
            ))?;
            eprintln!(
                "배포 manifest 갱신 실패; 마지막 검증 캐시 사용 (sequence: {}): {}",
                cached.sequence, update_error
            );
            cached.manifest
        }
    };
    Ok(DistributionManifests { selected, previous })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    #[test]
    fn fresh_and_stale_caches_cannot_downgrade_the_bundled_policy() {
        let root = tempfile::tempdir().unwrap();
        let bundled = bundled_verified_manifest().unwrap();
        let (cached, keys) = verified_fixture(2, "1.0.1");
        let position = || cached_position(root.path(), &keys, bundled);
        assert_eq!(position().1, bundled.sequence);
        assert_eq!(
            position().0.unwrap().manifest_sha256,
            bundled.manifest_sha256
        );
        cache_verified_manifest(root.path(), &cached).unwrap();
        assert_eq!(
            position().0.unwrap().manifest_sha256,
            bundled.manifest_sha256
        );
        let (newer, _) = verified_fixture(bundled.sequence + 1, "1.0.99");
        cache_verified_manifest(root.path(), &newer).unwrap();
        assert_eq!(position().0.unwrap().manifest_sha256, newer.manifest_sha256);
        let cached = newer;
        let installed_manifest = root
            .path()
            .join("generations")
            .join(&cached.manifest_sha256)
            .join(DISTRIBUTION_MANIFEST_ASSET);
        fs::write(installed_manifest, b"tampered").unwrap();
        assert!(cached_verified_manifest(root.path(), &keys).is_err());
        assert!(position().0.is_none());
    }

    #[test]
    fn all_channels_require_the_same_safe_descriptors() {
        let mut value = (*read_bundled_distribution_manifest().unwrap()).clone();
        let tag = value["releaseTag"].as_str().unwrap().to_owned();
        value["channels"]["prerelease"] = value["channels"]["stable"].clone();
        validate_distribution_manifest(&value, &tag).unwrap();
        value["channels"]["prerelease"]["runtime"]["id"] = json!("../outside");
        assert!(validate_distribution_manifest(&value, &tag).is_err());
        value["channels"]["prerelease"] = json!(null);
        value["channels"]["stable"]["clientBundle"]["lock"]["loaderVersion"] = json!("..");
        assert!(validate_distribution_manifest(&value, &tag).is_err());
    }

    #[test]
    fn conditional_304_requires_a_matching_verified_cache_and_the_releases_url() {
        let (manifest, signature, keys) = signed_fixture(2, "1.0.1");
        let cached = verify_manifest_bytes(manifest, signature, "1.0.1", &keys).unwrap();
        let (manifest, signature, _) = signed_fixture(3, "1.0.2");
        let other = verify_manifest_bytes(manifest, signature, "1.0.2", &keys).unwrap();
        let etag = HeaderValue::from_static(r#"W/"verified-list""#);
        assert!(is_single_etag(&etag));
        assert!(!is_single_etag(&HeaderValue::from_static("*")));
        let state = ReleaseCheckState {
            etag: Some((cached.manifest_sha256.clone(), etag.clone())),
            ..ReleaseCheckState::new()
        };
        assert!(state.etag_for(None).is_none());
        assert!(state.etag_for(Some(&other)).is_none());
        let client = distribution_client().unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let not_modified = || {
            Ok(tauri::http::Response::builder()
                .status(StatusCode::NOT_MODIFIED)
                .body(Vec::<u8>::new())
                .unwrap()
                .into())
        };
        let response = request_distribution_with(
            DISTRIBUTION_RELEASES_API,
            client,
            deadline,
            state.etag_for(Some(&cached)),
            |request| {
                assert_eq!(
                    request.build().unwrap().headers().get(IF_NONE_MATCH),
                    Some(&etag)
                );
                not_modified()
            },
        )
        .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_MODIFIED);
        let error = request_distribution_with(
            "https://github.com/release/distribution.json",
            client,
            deadline,
            Some(&etag),
            |request| {
                assert!(!request
                    .build()
                    .unwrap()
                    .headers()
                    .contains_key(IF_NONE_MATCH));
                not_modified()
            },
        )
        .unwrap_err();
        assert!(error.contains("HTTP 304"));
    }

    fn verified_fixture(
        sequence: u64,
        release_tag: &str,
    ) -> (VerifiedManifest, HashMap<String, VerifyingKey>) {
        let (manifest, signature, keys) = signed_fixture(sequence, release_tag);
        let verified = verify_manifest_bytes(manifest, signature, release_tag, &keys).unwrap();
        (verified, keys)
    }

    fn completed_check(
        base: &VerifiedManifest,
        completed_at: Instant,
        newer: Option<VerifiedManifest>,
    ) -> CompletedReleaseCheck {
        CompletedReleaseCheck {
            completed_at,
            minimum_sequence: base.sequence,
            cached_digest: Some(base.manifest_sha256.clone()),
            result: Ok(ReleaseCheck { newer, etag: None }),
        }
    }

    fn checks_with(completed: Option<CompletedReleaseCheck>) -> ReleaseChecks {
        ReleaseChecks {
            state: Mutex::new(ReleaseCheckState {
                completed,
                ..ReleaseCheckState::new()
            }),
            finished: Condvar::new(),
        }
    }

    #[test]
    fn completed_checks_are_bound_to_the_verified_cache_and_age() {
        let (current, _) = verified_fixture(4, "1.0.4");
        let (newer, _) = verified_fixture(5, "1.0.5");
        let digest = current.manifest_sha256.as_str();
        let start = Instant::now();
        let expired = start + RELEASE_CHECK_MAX_AGE + Duration::from_secs(1);

        let nothing_newer = completed_check(&current, start, None);
        for (sequence, digest, now, usable) in [
            (4, Some(digest), start, true),
            (4, Some(digest), start + RELEASE_CHECK_MAX_AGE, true),
            (4, Some(digest), expired, false),
            (5, Some(digest), start, false),
            (4, Some("different"), start, false),
            (4, None, start, false),
        ] {
            assert_eq!(
                nothing_newer.is_usable(sequence, digest, start, now),
                usable
            );
        }

        let found = completed_check(&current, start, Some(newer));
        assert!(found.is_usable(4, Some(digest), expired, expired));
        assert!(!found.is_usable(5, Some(digest), start, start));

        let failed = CompletedReleaseCheck::new(Err("offline".to_string()));
        assert!(failed.is_usable(4, Some(digest), start, failed.completed_at));
        let later = failed.completed_at + Duration::from_millis(1);
        assert!(!failed.is_usable(4, Some(digest), later, later));
    }

    #[test]
    fn a_recent_check_launches_at_once_and_refreshes_in_the_background() {
        let root = tempfile::tempdir().unwrap();
        let (current, keys) = verified_fixture(4, "1.0.4");
        cache_verified_manifest(root.path(), &current).unwrap();

        for (age, refreshes) in [(0, 0), (90, 1)] {
            let completed_at = Instant::now() - Duration::from_secs(age);
            let checks = checks_with(Some(completed_check(&current, completed_at, None)));
            let started = std::cell::Cell::new(0);
            // Launching twice must not lose the answer after its first use.
            for launch in 1..=2 {
                let manifests = select_distribution_manifest(
                    &checks,
                    root.path(),
                    &keys,
                    &current,
                    Instant::now(),
                    |_| started.set(started.get() + 1),
                )
                .unwrap();
                assert_eq!(manifests.selected["sequence"], 4);
                assert_eq!(started.get(), refreshes * launch);
            }
        }
    }

    #[test]
    fn a_slow_check_launches_the_cache_and_applies_the_release_next_time() {
        let root = tempfile::tempdir().unwrap();
        let (current, keys) = verified_fixture(4, "1.0.4");
        let (newer, _) = verified_fixture(5, "1.0.5");
        cache_verified_manifest(root.path(), &current).unwrap();
        let checks = checks_with(None);
        let started = std::cell::Cell::new(false);

        let nearly_waited = Instant::now() - (CACHED_LAUNCH_WAIT - Duration::from_millis(100));
        let first = select_distribution_manifest(
            &checks,
            root.path(),
            &keys,
            &current,
            nearly_waited,
            |_| {
                started.set(true);
            },
        )
        .unwrap();
        assert!(started.get());
        assert!(nearly_waited.elapsed() >= CACHED_LAUNCH_WAIT);
        assert_eq!(first.selected["sequence"], 4);

        let found_at = Instant::now() - Duration::from_secs(30);
        checks.state.lock().unwrap().completed =
            Some(completed_check(&current, found_at, Some(newer.clone())));
        for previous in [4, 5] {
            let next = select_distribution_manifest(
                &checks,
                root.path(),
                &keys,
                &current,
                Instant::now(),
                |_| panic!("a fresh answer needs no other check"),
            )
            .unwrap();
            assert_eq!(next.selected["sequence"], 5);
            assert_eq!(next.previous.unwrap()["sequence"], previous);
        }
        let cached = cached_verified_manifest(root.path(), &keys).unwrap();
        assert_eq!(cached.manifest_sha256, newer.manifest_sha256);
    }

    #[test]
    fn a_launch_applies_a_release_found_while_it_waits() {
        let root = tempfile::tempdir().unwrap();
        let (current, keys) = verified_fixture(4, "1.0.4");
        let (newer, _) = verified_fixture(5, "1.0.5");
        cache_verified_manifest(root.path(), &current).unwrap();
        let checks = checks_with(None);

        std::thread::scope(|scope| {
            let selected = select_distribution_manifest(
                &checks,
                root.path(),
                &keys,
                &current,
                Instant::now(),
                |state| {
                    assert!(!std::mem::replace(&mut state.running, true));
                    scope.spawn(|| {
                        let found = completed_check(&current, Instant::now(), Some(newer.clone()));
                        checks.state.lock().unwrap().completed = Some(found);
                        checks.finished.notify_all();
                    });
                },
            )
            .unwrap();
            assert_eq!(selected.selected["sequence"], 5);
        });
    }

    #[test]
    fn a_failed_check_can_launch_the_verified_bundle_or_cache() {
        let root = tempfile::tempdir().unwrap();
        let (current, keys) = verified_fixture(4, "1.0.4");
        let select = || {
            let requested_at = Instant::now();
            let failed = CompletedReleaseCheck::new(Err("offline".to_string()));
            select_distribution_manifest(
                &checks_with(Some(failed)),
                root.path(),
                &keys,
                &current,
                requested_at,
                |_| panic!("the failure belongs to this launch"),
            )
        };

        assert_eq!(select().unwrap().selected["sequence"], current.sequence);
        cache_verified_manifest(root.path(), &current).unwrap();
        assert_eq!(select().unwrap().selected["sequence"], 4);
    }

    #[test]
    fn immutable_candidate_cache_reverifies_signatures_and_separates_release_identity() {
        let root = std::env::temp_dir().join(format!(
            "egoverse-candidate-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let candidate = ReleaseCandidate {
            tag: "1.0.1".to_string(),
            manifest_url: "https://github.com/release/distribution.json".to_string(),
            signature_url: "https://github.com/release/distribution.json.sig".to_string(),
        };
        let (manifest, signature, keys) = signed_fixture(2, &candidate.tag);
        let mut verified =
            verify_manifest_bytes(manifest, signature, &candidate.tag, &keys).unwrap();
        write_candidate_cache(&root, &candidate, &verified).unwrap();
        assert_eq!(
            read_candidate_cache(&root, &candidate, &keys)
                .unwrap()
                .manifest_sha256,
            verified.manifest_sha256
        );
        let mut other = candidate.clone();
        other.manifest_url.push_str("?different-asset");
        assert!(read_candidate_cache(&root, &other, &keys).is_err());
        assert!(read_candidate_cache(&root, &candidate, &HashMap::new()).is_err());
        verified.manifest_bytes.push(b' ');
        write_candidate_cache(&root, &candidate, &verified).unwrap();
        assert!(read_candidate_cache(&root, &candidate, &keys).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn an_expired_distribution_budget_never_starts_a_request() {
        let deadline = std::time::Instant::now() - Duration::from_secs(1);
        let client = reqwest::blocking::Client::new();
        let error = fetch_distribution_bytes("https://github.com/unused", 128, &client, deadline)
            .unwrap_err();
        assert!(error.contains("제한 시간"));
    }

    #[test]
    fn accepts_tracked_distribution_with_complete_runtime_inventory() {
        let manifest: Value =
            serde_json::from_str(include_str!("../../config/distribution.json")).unwrap();
        let runtime_lock: Value =
            serde_json::from_str(include_str!("../../config/runtime-artifacts.lock.json")).unwrap();
        assert_eq!(
            manifest["channels"]["stable"]["runtime"]["managedFiles"],
            runtime_lock["files"]
        );
        validate_distribution_manifest(&manifest, manifest["releaseTag"].as_str().unwrap())
            .expect("the tracked full runtime inventory must be accepted");
    }

    fn test_manifest(sequence: u64, release_tag: &str) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "schemaVersion": 2,
            "sequence": sequence,
            "releaseTag": release_tag,
            "launcherVersion": release_tag,
            "channels": {
                "stable": {
                    "version": release_tag,
                    "runtime": {
                        "id": "java-25",
                        "version": "25",
                        "url": "https://github.com/example/runtime.zip",
                        "executablePath": "bin/javaw.exe",
                        "executableSize": 1,
                        "executableSha256": "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee",
                        "size": 1,
                        "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                        "managedFiles": [{
                            "path": "bin/javaw.exe",
                            "size": 1,
                            "sha256": "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"
                        }]
                    },
                    "clientBundle": {
                        "sourceType": "fabricRemote",
                        "loaderVersion": "0.19.3",
                        "lock": {
                            "schemaVersion": 1,
                            "minecraftVersion": "1.21.11",
                            "loaderVersion": "0.19.3",
                            "versionMetadata": {
                                "url": "https://piston-meta.mojang.com/version.json",
                                "size": 1,
                                "sha256": "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff"
                            },
                            "fabricProfile": {
                                "url": "https://meta.fabricmc.net/profile.json",
                                "size": 1,
                                "sha256": "1111111111111111111111111111111111111111111111111111111111111111"
                            },
                            "artifacts": [{
                                "url": "https://libraries.minecraft.net/example.jar",
                                "path": "example/example.jar",
                                "kind": "library",
                                "size": 1,
                                "sha256": "2222222222222222222222222222222222222222222222222222222222222222"
                            }]
                        }
                    },
                    "releaseArchives": {
                        "mods": {
                            "url": "https://github.com/example/mods.zip",
                            "size": 1,
                            "sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
                        }
                    },
                    "modpackManifest": {
                        "files": [{
                            "path": "mods/example.jar",
                            "kind": "mod",
                            "required": true,
                            "size": 1,
                            "sha256": "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"
                        }]
                    }
                }
            }
        }))
        .expect("test manifest serialization must succeed")
    }

    fn signed_fixture(
        sequence: u64,
        release_tag: &str,
    ) -> (Vec<u8>, Vec<u8>, HashMap<String, VerifyingKey>) {
        let signing_key = SigningKey::from_bytes(&[7_u8; 32]);
        let manifest = test_manifest(sequence, release_tag);
        let digest = format!("{:x}", Sha256::digest(&manifest));
        let input = format!("{DISTRIBUTION_SIGNATURE_DOMAIN}\ntest-key\n{digest}\n");
        let signature = signing_key.sign(input.as_bytes());
        let sidecar = serde_json::to_vec(&json!({
            "schemaVersion": 1,
            "algorithm": "Ed25519",
            "keyId": "test-key",
            "manifestSha256": digest,
            "signature": base64::engine::general_purpose::STANDARD.encode(signature.to_bytes())
        }))
        .expect("test sidecar serialization must succeed");
        let keys = HashMap::from([("test-key".to_string(), signing_key.verifying_key())]);
        (manifest, sidecar, keys)
    }

    #[test]
    fn verifies_exact_manifest_bytes_and_signature() {
        let (manifest, sidecar, keys) = signed_fixture(2, "1.0.1");
        let verified = verify_manifest_bytes(manifest, sidecar, "1.0.1", &keys)
            .expect("valid signature must pass");
        assert_eq!(verified.sequence, 2);
    }

    #[test]
    fn rejects_one_byte_manifest_tampering() {
        let (mut manifest, sidecar, keys) = signed_fixture(2, "1.0.1");
        manifest.push(b' ');
        let error = verify_manifest_bytes(manifest, sidecar, "1.0.1", &keys)
            .expect_err("tampered manifest must fail");
        assert!(error.contains("digest"));
    }

    #[test]
    fn rejects_wrong_key_and_release_tag() {
        let (manifest, sidecar, _) = signed_fixture(2, "1.0.1");
        let wrong_key = SigningKey::from_bytes(&[9_u8; 32]).verifying_key();
        let keys = HashMap::from([("test-key".to_string(), wrong_key)]);
        assert!(verify_manifest_bytes(manifest.clone(), sidecar.clone(), "1.0.1", &keys).is_err());

        let (_, _, valid_keys) = signed_fixture(2, "1.0.1");
        assert!(verify_manifest_bytes(manifest, sidecar, "1.0.2", &valid_keys).is_err());
    }

    #[test]
    fn rejects_unsafe_or_duplicate_manifest_paths() {
        let mut manifest: Value =
            serde_json::from_slice(&test_manifest(2, "1.0.1")).expect("test manifest must parse");
        manifest["channels"]["stable"]["modpackManifest"]["files"] = json!([
            {
                "path": "mods/Example.jar",
                "size": 1,
                "sha256": "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"
            },
            {
                "path": "mods/example.jar",
                "size": 1,
                "sha256": "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd"
            }
        ]);
        assert!(validate_distribution_manifest(&manifest, "1.0.1").is_err());
        manifest["channels"]["stable"]["modpackManifest"]["files"][1]["path"] =
            Value::String("../escape.jar".to_string());
        assert!(validate_distribution_manifest(&manifest, "1.0.1").is_err());
    }

    #[test]
    fn release_candidates_require_immutable_non_prerelease_assets() {
        let releases = serde_json::to_vec(&json!([
            {
                "draft": false,
                "prerelease": false,
                "immutable": true,
                "tag_name": "1.0.1",
                "assets": [
                    {"name": "distribution.json", "browser_download_url": "https://github.com/manifest"},
                    {"name": "distribution.json.sig", "browser_download_url": "https://github.com/signature"}
                ]
            },
            {
                "draft": false,
                "prerelease": true,
                "immutable": true,
                "tag_name": "1.0.2",
                "assets": []
            }
        ]))
        .expect("release fixture must serialize");
        let candidates = release_candidates(&releases).expect("release fixture must parse");
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].tag, "1.0.1");
    }
}
