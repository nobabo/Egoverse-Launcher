use crate::*;
use std::collections::HashMap;
use std::net::{TcpListener, TcpStream};
use std::time::Instant;
use tauri_plugin_opener::OpenerExt;

const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(120);
const SIGN_IN_POLL_INTERVAL: Duration = Duration::from_millis(50);
const AUTH_PAGE_LOAD_TIMEOUT: Duration = Duration::from_secs(15);

enum SignInPhase {
    Idle,
    Authorizing(Arc<AtomicBool>),
    Exchanging,
}

static SIGN_IN_PHASE: Mutex<SignInPhase> = Mutex::new(SignInPhase::Idle);

pub(crate) struct SignInAttempt {
    cancelled: Arc<AtomicBool>,
}

impl SignInAttempt {
    pub(crate) fn begin() -> Option<Self> {
        let mut phase = SIGN_IN_PHASE.lock().unwrap();
        if !matches!(*phase, SignInPhase::Idle) {
            return None;
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        *phase = SignInPhase::Authorizing(cancelled.clone());
        Some(Self { cancelled })
    }

    pub(crate) fn cancel() {
        if let SignInPhase::Authorizing(cancelled) = &*SIGN_IN_PHASE.lock().unwrap() {
            cancelled.store(true, Ordering::SeqCst);
        }
    }

    fn begin_exchange(&self) -> Result<(), AuthError> {
        let mut phase = SIGN_IN_PHASE.lock().unwrap();
        check_sign_in_cancelled(&self.cancelled)?;
        *phase = SignInPhase::Exchanging;
        Ok(())
    }
}

impl Drop for SignInAttempt {
    fn drop(&mut self) {
        *SIGN_IN_PHASE.lock().unwrap() = SignInPhase::Idle;
    }
}

fn sign_in_cancelled() -> AuthError {
    AuthError::new("AUTH_CANCELLED", "로그인을 취소했습니다.")
}

fn check_sign_in_cancelled(cancelled: &AtomicBool) -> Result<(), AuthError> {
    if cancelled.load(Ordering::SeqCst) {
        return Err(sign_in_cancelled());
    }
    Ok(())
}

fn sign_in_timeout() -> AuthError {
    AuthError::new("AUTH_TIMEOUT", "Microsoft 로그인이 시간 초과되었습니다.")
}

pub(crate) fn create_random_base64url(byte_len: usize) -> String {
    let mut bytes = vec![0; byte_len];
    getrandom::fill(&mut bytes).expect("OS random source must be available for OAuth PKCE");
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

pub(crate) fn create_code_verifier() -> String {
    create_random_base64url(64)
}

pub(crate) fn create_oauth_state() -> String {
    create_random_base64url(24)
}

pub(crate) fn create_code_challenge(code_verifier: &str) -> String {
    let digest = Sha256::digest(code_verifier.as_bytes());
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest)
}

pub(crate) fn is_matching_redirect_url(target_url: &Url, redirect_url: &Url) -> bool {
    target_url.scheme() == redirect_url.scheme()
        && target_url.username() == redirect_url.username()
        && target_url.password() == redirect_url.password()
        && target_url.host_str() == redirect_url.host_str()
        && target_url.port_or_known_default() == redirect_url.port_or_known_default()
        && target_url.path() == redirect_url.path()
}

pub(crate) const OAUTH_WEBVIEW_HOSTS: &[&str] = &["login.microsoftonline.com", "login.live.com"];

pub(crate) fn is_allowed_oauth_webview_navigation(target_url: &Url) -> bool {
    target_url.scheme() == "https"
        && target_url.username().is_empty()
        && target_url.password().is_none()
        && target_url.port_or_known_default() == Some(443)
        && target_url.fragment().is_none()
        && target_url.host_str().is_some_and(|host| {
            OAUTH_WEBVIEW_HOSTS
                .iter()
                .any(|allowed| host.eq_ignore_ascii_case(allowed))
        })
}

pub(crate) fn parse_oauth_callback(
    target_url: &Url,
    redirect_url: &Url,
    expected_state: &str,
    code_verifier: &str,
) -> Result<AuthGrant, AuthError> {
    if !is_matching_redirect_url(target_url, redirect_url) || target_url.fragment().is_some() {
        return Err(AuthError::new(
            "AUTH_REDIRECT_MISMATCH",
            "로그인 redirect URI가 일치하지 않습니다.",
        ));
    }

    let mut values = HashMap::<String, String>::new();
    for (key, value) in target_url.query_pairs() {
        if !matches!(
            key.as_ref(),
            "code" | "state" | "session_state" | "error" | "error_description"
        ) {
            return Err(AuthError::new(
                "AUTH_REDIRECT_INVALID",
                "로그인 redirect에 예상하지 않은 매개변수가 있습니다.",
            ));
        }
        if values
            .insert(key.into_owned(), value.into_owned())
            .is_some()
        {
            return Err(AuthError::new(
                "AUTH_REDIRECT_INVALID",
                "로그인 redirect에 중복 매개변수가 있습니다.",
            ));
        }
    }

    if values.get("state").map(String::as_str) != Some(expected_state) {
        return Err(AuthError::new(
            "AUTH_STATE_MISMATCH",
            "로그인 상태를 확인하지 못했습니다. 다시 시도해 주세요.",
        ));
    }

    if let Some(code) = values.get("code").filter(|value| !value.is_empty()) {
        if values.contains_key("error") {
            return Err(AuthError::new(
                "AUTH_REDIRECT_INVALID",
                "로그인 redirect에 code와 error가 함께 있습니다.",
            ));
        }
        return Ok(AuthGrant {
            code: code.clone(),
            code_verifier: code_verifier.to_string(),
            redirect_uri: redirect_url.to_string(),
        });
    }

    if !values.contains_key("error") {
        return Err(AuthError::new(
            "AUTH_REDIRECT_INVALID",
            "로그인 응답 코드가 없습니다.",
        ));
    }
    if values.get("error").map(String::as_str) == Some("access_denied") {
        return Err(sign_in_cancelled());
    }

    Err(AuthError::new(
        "AUTH_FAILED",
        normalize_auth_error_message(
            values
                .get("error_description")
                .or_else(|| values.get("error"))
                .map(String::as_str),
            "Microsoft sign-in was cancelled.".to_string(),
        ),
    ))
}

pub(crate) fn normalize_auth_error_message(value: Option<&str>, fallback: String) -> String {
    value
        .map(str::trim)
        .filter(|message| !message.is_empty())
        .map(str::to_string)
        .unwrap_or(fallback)
}

pub(crate) fn extract_error_message(payload: &Value, status: u16) -> String {
    match payload {
        Value::String(value) => normalize_auth_error_message(
            Some(value),
            format!("Request failed with status {status}"),
        ),
        Value::Object(object) => normalize_auth_error_message(
            object
                .get("error_description")
                .or_else(|| object.get("errorMessage"))
                .or_else(|| object.get("error"))
                .or_else(|| object.get("developerMessage"))
                .or_else(|| payload.pointer("/details/errorMessage"))
                .or_else(|| payload.pointer("/details/message"))
                .and_then(Value::as_str),
            format!("Request failed with status {status}"),
        ),
        _ => format!("Request failed with status {status}"),
    }
}

pub(crate) fn classify_auth_error(error: AuthError) -> AuthError {
    if error.code == "AUTH_MINECRAFT_OWNERSHIP_REQUIRED" {
        return AuthError::new(
            "AUTH_MINECRAFT_OWNERSHIP_REQUIRED",
            "마인크래프트를 구매하지 않은 계정입니다.",
        );
    }

    if error.code == "AUTH_REFRESH_REQUIRED"
        || error.message.contains("invalid_grant")
        || error.message.contains("AADSTS70000")
        || error.message.contains("AADSTS700082")
    {
        return AuthError::new(
            "AUTH_REFRESH_EXPIRED",
            "저장된 로그인 세션을 갱신할 수 없습니다. 계정 탭에서 연결 해제 후 다시 로그인해 주세요.",
        );
    }

    if error.status == Some(404)
        && error
            .url
            .as_deref()
            .is_some_and(|url| url.contains("/minecraft/profile"))
    {
        return AuthError::new(
            "AUTH_MINECRAFT_PROFILE_NOT_FOUND",
            "Microsoft 로그인은 완료됐지만 Minecraft Java 프로필을 찾지 못했습니다. 공식 Minecraft Launcher 또는 minecraft.net에서 Java 프로필 이름을 한 번 생성한 뒤 다시 시도해 주세요.",
        );
    }

    if error.message.contains("Invalid app registration")
        || error.message.contains("aka.ms/AppRegInfo")
    {
        return AuthError::new(
            "AUTH_INVALID_APP_REGISTRATION",
            "현재 microsoftClientId는 Microsoft/Minecraft 인증에 사용할 수 있는 app registration으로 승인되지 않았습니다. config/app.config.json의 microsoftClientId와 redirect URI 설정을 확인하고, Minecraft/Xbox 인증이 허용된 앱 ID로 교체해 주세요.",
        );
    }

    if error.message.contains("AADSTS7000218")
        || error.message.contains("client_secret")
        || error.message.contains("client_assertion")
    {
        return AuthError::new(
            "AUTH_PUBLIC_CLIENT_MISCONFIGURED",
            "현재 Microsoft app registration이 public client로 올바르게 설정되지 않아 토큰 교환에 실패했습니다. Azure App registrations > Authentication에서 mobile/desktop redirect URI와 public client flow 설정을 확인해 주세요.",
        );
    }

    if error.message.contains("AADSTS50011") || error.message.contains("redirect_uri") {
        return AuthError::new(
            "AUTH_REDIRECT_URI_MISMATCH",
            "현재 Microsoft app registration에 redirect URI가 일치하지 않습니다. config/app.config.json의 microsoftRedirectUri와 Azure App registrations의 redirect URI를 동일하게 맞춰 주세요.",
        );
    }

    if error.status.is_some_and(|status| status >= 500) {
        return AuthError::new(
            "AUTH_REMOTE_SERVICE_UNAVAILABLE",
            "Microsoft 또는 Minecraft 인증 서버가 현재 올바르게 응답하지 않고 있습니다. 잠시 후 다시 시도해 주세요.",
        );
    }

    error
}

pub(crate) fn request_json(
    request: reqwest::blocking::RequestBuilder,
    url: &str,
) -> Result<Value, AuthError> {
    let response = request
        .send()
        .map_err(|error| AuthError::new("AUTH_NETWORK_ERROR", error.to_string()))?;
    let status = response.status();
    let payload = response.json::<Value>().unwrap_or(Value::Null);

    if !status.is_success() {
        return Err(AuthError::http(url, status.as_u16(), &payload));
    }

    Ok(payload)
}

pub(crate) fn auth_http_client() -> Result<reqwest::blocking::Client, AuthError> {
    reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(AUTH_HTTP_CONNECT_TIMEOUT_SECONDS))
        .timeout(Duration::from_secs(AUTH_HTTP_REQUEST_TIMEOUT_SECONDS))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| AuthError::new("AUTH_CLIENT_FAILED", error.to_string()))
}

pub(crate) fn string_field(payload: &Value, field: &str) -> Result<String, AuthError> {
    payload
        .get(field)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| {
            AuthError::new(
                "AUTH_UNEXPECTED_RESPONSE",
                format!("Missing auth response field: {field}"),
            )
        })
}

pub(crate) fn request_microsoft_tokens(
    client: &reqwest::blocking::Client,
    client_id: &str,
    form: &[(&str, &str)],
) -> Result<Value, AuthError> {
    let url = "https://login.microsoftonline.com/consumers/oauth2/v2.0/token";
    let mut body = vec![
        ("client_id", client_id),
        ("scope", "XboxLive.signin offline_access"),
    ];
    body.extend_from_slice(form);

    request_json(
        client
            .post(url)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .form(&body),
        url,
    )
}

pub(crate) fn exchange_authorization_code(
    client: &reqwest::blocking::Client,
    client_id: &str,
    redirect_uri: &str,
    code: &str,
    code_verifier: &str,
) -> Result<Value, AuthError> {
    request_microsoft_tokens(
        client,
        client_id,
        &[
            ("code", code),
            ("redirect_uri", redirect_uri),
            ("grant_type", "authorization_code"),
            ("code_verifier", code_verifier),
        ],
    )
}

pub(crate) fn exchange_refresh_token(
    client: &reqwest::blocking::Client,
    client_id: &str,
    refresh_token: &str,
) -> Result<Value, AuthError> {
    request_microsoft_tokens(
        client,
        client_id,
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
        ],
    )
}

pub(crate) fn exchange_microsoft_tokens_for_minecraft(
    client: &reqwest::blocking::Client,
    microsoft_access_token: &str,
) -> Result<MinecraftSession, AuthError> {
    let xbox_url = "https://user.auth.xboxlive.com/user/authenticate";
    let xbox_response = request_json(
        client
            .post(xbox_url)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json")
            .json(&json!({
                "Properties": {
                    "AuthMethod": "RPS",
                    "SiteName": "user.auth.xboxlive.com",
                    "RpsTicket": format!("d={microsoft_access_token}")
                },
                "RelyingParty": "http://auth.xboxlive.com",
                "TokenType": "JWT"
            })),
        xbox_url,
    )?;
    let xbox_token = string_field(&xbox_response, "Token")?;
    let user_hash = xbox_response
        .pointer("/DisplayClaims/xui/0/uhs")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| AuthError::new("AUTH_UNEXPECTED_RESPONSE", "Missing Xbox user hash"))?;

    let xsts_url = "https://xsts.auth.xboxlive.com/xsts/authorize";
    let xsts_response = request_json(
        client
            .post(xsts_url)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json")
            .json(&json!({
                "Properties": {
                    "SandboxId": "RETAIL",
                    "UserTokens": [xbox_token]
                },
                "RelyingParty": "rp://api.minecraftservices.com/",
                "TokenType": "JWT"
            })),
        xsts_url,
    )?;
    let xsts_token = string_field(&xsts_response, "Token")?;

    let minecraft_login_url = "https://api.minecraftservices.com/authentication/login_with_xbox";
    let minecraft_login_response = request_json(
        client
            .post(minecraft_login_url)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json")
            .json(&json!({
                "identityToken": format!("XBL3.0 x={user_hash};{xsts_token}")
            })),
        minecraft_login_url,
    )?;
    let minecraft_access_token = string_field(&minecraft_login_response, "access_token")?;
    let minecraft_expires_in = minecraft_login_response
        .get("expires_in")
        .and_then(Value::as_i64)
        .unwrap_or(DEFAULT_MINECRAFT_TOKEN_EXPIRES_IN_SECONDS);

    let ownership_url = "https://api.minecraftservices.com/entitlements/mcstore";
    let ownership_response = request_json(
        client
            .get(ownership_url)
            .header("Authorization", format!("Bearer {minecraft_access_token}")),
        ownership_url,
    )?;

    let has_ownership = ownership_response
        .get("items")
        .and_then(Value::as_array)
        .is_some_and(|items| {
            items.iter().any(|item| {
                matches!(
                    item.get("name").and_then(Value::as_str),
                    Some("game_minecraft") | Some("product_minecraft")
                )
            })
        });

    if !has_ownership {
        return Err(AuthError::new(
            "AUTH_MINECRAFT_OWNERSHIP_REQUIRED",
            "Minecraft entitlement not found for this account.",
        ));
    }

    let profile_url = "https://api.minecraftservices.com/minecraft/profile";
    let profile_response = request_json(
        client
            .get(profile_url)
            .header("Authorization", format!("Bearer {minecraft_access_token}")),
        profile_url,
    )?;
    let profile_id = string_field(&profile_response, "id")?;
    let player_name = string_field(&profile_response, "name")?;

    Ok(MinecraftSession {
        access_token: minecraft_access_token,
        player_name,
        profile_id,
        expires_in: minecraft_expires_in,
    })
}

pub(crate) fn auth_session_payload(
    refresh_token: String,
    minecraft_session: MinecraftSession,
    refreshed: bool,
) -> Value {
    json!({
        "source": "microsoft",
        "refreshToken": refresh_token,
        "accessToken": minecraft_session.access_token,
        "playerName": minecraft_session.player_name,
        "profileId": minecraft_session.profile_id,
        "expiresAt": now_ms() + (minecraft_session.expires_in * 1000),
        "refreshedAt": if refreshed { Value::from(now_ms()) } else { Value::Null }
    })
}

pub(crate) fn microsoft_auth_config(app_config: &Value) -> Result<(String, String), AuthError> {
    let client_id = app_config
        .get("microsoftClientId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let redirect_uri = app_config
        .get("microsoftRedirectUri")
        .and_then(Value::as_str)
        .unwrap_or("https://login.microsoftonline.com/common/oauth2/nativeclient")
        .trim()
        .to_string();

    if client_id.is_empty() {
        return Err(AuthError::new(
            "AUTH_NOT_CONFIGURED",
            "Set microsoftClientId in config/app.config.json before using sign-in.",
        ));
    }

    Ok((client_id, redirect_uri))
}

pub(crate) fn microsoft_loopback_redirect_uri(app_config: &Value) -> Result<String, AuthError> {
    let redirect_uri = app_config
        .get("microsoftLoopbackRedirectUri")
        .and_then(Value::as_str)
        .unwrap_or("http://localhost")
        .trim()
        .to_string();
    let redirect_url = Url::parse(&redirect_uri)
        .map_err(|error| AuthError::new("AUTH_REDIRECT_INVALID", error.to_string()))?;

    if !is_external_loopback_redirect(&redirect_url) {
        return Err(AuthError::new(
            "AUTH_REDIRECT_INVALID",
            "외부 브라우저 로그인에는 등록된 http://localhost 또는 http://127.0.0.1 주소가 필요합니다.",
        ));
    }

    Ok(redirect_uri)
}

pub(crate) fn auth_session_needs_refresh(session: &Map<String, Value>) -> bool {
    session
        .get("expiresAt")
        .and_then(Value::as_i64)
        .is_none_or(|expires_at| expires_at <= now_ms() + AUTH_REFRESH_MARGIN_MS)
}

pub(crate) fn set_active_auth_session(user_config: &mut Value, session: Value) {
    let Some(config) = user_config.as_object_mut() else {
        return;
    };
    let profile_id = session
        .get("profileId")
        .and_then(Value::as_str)
        .map(str::to_string);
    let accounts = config
        .entry("authAccounts".to_string())
        .or_insert_with(|| Value::Array(Vec::new()));

    if !accounts.is_array() {
        *accounts = Value::Array(Vec::new());
    }

    if let Some(accounts) = accounts.as_array_mut() {
        if let Some(index) = profile_id.as_deref().and_then(|profile_id| {
            accounts.iter().position(|account| {
                account.get("profileId").and_then(Value::as_str) == Some(profile_id)
            })
        }) {
            accounts[index] = session.clone();
        } else {
            accounts.push(session.clone());
        }
    }

    config.insert("authSession".to_string(), session);
}

// Refresh tokens rotate, so only one refresh may run at a time.
pub(crate) fn lock_auth_refresh() -> Result<std::sync::MutexGuard<'static, ()>, String> {
    AUTH_REFRESH_LOCK
        .lock()
        .map_err(|_| "로그인 세션 갱신 잠금이 손상되었습니다.".to_string())
}

// The config can change while a refresh is on the network. Returns the session to use,
// or None when the account was removed in the meantime.
fn store_refreshed_session(config: &mut Value, started: &Value, refreshed: Value) -> Option<Value> {
    let same_account = |session: &Value| {
        session.is_object() && session.get("profileId") == started.get("profileId")
    };
    let is_active = config.get("authSession").is_some_and(same_account);
    let index = config
        .get("authAccounts")
        .and_then(Value::as_array)
        .and_then(|accounts| accounts.iter().position(same_account));
    let stored = match index {
        _ if is_active => &config["authSession"],
        Some(index) => &config["authAccounts"][index],
        None => return None,
    };
    // A sign-in that finished during the refresh is newer than this result.
    if stored.get("refreshToken") != started.get("refreshToken") {
        return Some(stored.clone());
    }

    if is_active {
        set_active_auth_session(config, refreshed.clone());
    } else if let Some(index) = index {
        config["authAccounts"][index] = refreshed.clone();
    }
    Some(refreshed)
}

// Hold the auth refresh lock across loading and refreshing. The user config mutation lock is
// taken only to save, so account and settings changes never wait for the network.
pub(crate) fn refresh_auth_session_if_needed(
    user_config: &mut Value,
    app_config: Option<&Value>,
) -> Result<bool, AuthError> {
    let Some(session) = user_config.get("authSession").and_then(Value::as_object) else {
        return Ok(false);
    };

    if !auth_session_needs_refresh(session) {
        return Ok(false);
    }

    let refresh_token = session
        .get("refreshToken")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .map(str::to_string)
        .ok_or_else(|| {
            AuthError::new(
                "AUTH_REFRESH_REQUIRED",
                "Saved auth session does not include a refresh token.",
            )
        })?;
    let (client_id, _) = match app_config {
        Some(config) => microsoft_auth_config(config)?,
        None => microsoft_auth_config(
            &load_app_config().map_err(|error| AuthError::new("AUTH_CONFIG_FAILED", error))?,
        )?,
    };
    let client = auth_http_client()?;
    let microsoft_tokens = exchange_refresh_token(&client, &client_id, &refresh_token)?;
    let microsoft_access_token = string_field(&microsoft_tokens, "access_token")?;
    let next_refresh_token = microsoft_tokens
        .get("refresh_token")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .map(str::to_string)
        .unwrap_or(refresh_token);
    let minecraft_session =
        exchange_microsoft_tokens_for_minecraft(&client, &microsoft_access_token)?;
    let refreshed_session = auth_session_payload(next_refresh_token, minecraft_session, true);

    let _mutation_guard =
        lock_user_config_mutation().map_err(|error| AuthError::new("AUTH_CONFIG_FAILED", error))?;
    let mut latest = load_or_create_user_config()
        .map_err(|error| AuthError::new("AUTH_CONFIG_FAILED", error))?;
    let previous = latest.clone();
    let started = &user_config["authSession"];
    let Some(session) = store_refreshed_session(&mut latest, started, refreshed_session) else {
        return Err(AuthError::new(
            "AUTH_ACCOUNT_REMOVED",
            "로그인 세션을 갱신하는 동안 계정 연결이 해제되었습니다. 계정을 다시 선택해 주세요.",
        ));
    };

    save_user_config_if_changed(&previous, &latest)
        .map_err(|error| AuthError::new("AUTH_CONFIG_FAILED", error))?;
    // The caller keeps the account it started with, even if another one was selected since.
    latest["authSession"] = session;
    *user_config = latest;
    Ok(true)
}

pub(crate) fn prefetch_auth_session() -> Result<(), AuthError> {
    if !user_config_path().is_file() {
        return Ok(());
    }
    let _refresh_guard =
        lock_auth_refresh().map_err(|error| AuthError::new("AUTH_CONFIG_FAILED", error))?;
    let mut user_config = load_or_create_user_config()
        .map_err(|error| AuthError::new("AUTH_CONFIG_FAILED", error))?;
    refresh_auth_session_if_needed(&mut user_config, None)?;
    Ok(())
}

pub(crate) fn is_external_loopback_redirect(redirect_url: &Url) -> bool {
    redirect_url.scheme() == "http"
        && redirect_url.username().is_empty()
        && redirect_url.password().is_none()
        && matches!(redirect_url.host_str(), Some("localhost" | "127.0.0.1"))
        && redirect_url.port().is_none()
        && redirect_url.path() == "/"
        && redirect_url.query().is_none()
        && redirect_url.fragment().is_none()
}

fn read_loopback_request(stream: &mut TcpStream) -> Result<Vec<u8>, AuthError> {
    const MAX_HEADER_BYTES: usize = 16 * 1024;
    let deadline = Instant::now() + Duration::from_secs(2);
    stream
        .set_write_timeout(Some(Duration::from_millis(500)))
        .map_err(|error| AuthError::new("AUTH_LOOPBACK_FAILED", error.to_string()))?;
    let mut request = Vec::new();
    let mut chunk = [0_u8; 1024];
    while !request.windows(4).any(|window| window == b"\r\n\r\n") {
        stream
            .set_read_timeout(Some(deadline.saturating_duration_since(Instant::now())))
            .map_err(|error| AuthError::new("AUTH_LOOPBACK_FAILED", error.to_string()))?;
        let count = stream
            .read(&mut chunk)
            .map_err(|error| AuthError::new("AUTH_LOOPBACK_FAILED", error.to_string()))?;
        if count == 0 {
            return Err(AuthError::new(
                "AUTH_LOOPBACK_INVALID",
                "OAuth loopback 요청이 완전하지 않습니다.",
            ));
        }
        request.extend_from_slice(&chunk[..count]);
        if request.len() > MAX_HEADER_BYTES {
            return Err(AuthError::new(
                "AUTH_LOOPBACK_INVALID",
                "OAuth loopback 요청 헤더가 제한을 초과했습니다.",
            ));
        }
    }
    Ok(request)
}

pub(crate) fn parse_loopback_request_url(
    request: &[u8],
    expected_redirect: &Url,
) -> Result<Url, AuthError> {
    let request = std::str::from_utf8(request).map_err(|_| {
        AuthError::new(
            "AUTH_LOOPBACK_INVALID",
            "OAuth loopback 요청은 UTF-8이어야 합니다.",
        )
    })?;
    let header_end = request.find("\r\n\r\n").ok_or_else(|| {
        AuthError::new(
            "AUTH_LOOPBACK_INVALID",
            "OAuth loopback 요청 헤더가 완전하지 않습니다.",
        )
    })?;
    let mut lines = request[..header_end].split("\r\n");
    let request_line = lines.next().unwrap_or_default();
    let mut request_parts = request_line.split(' ');
    let method = request_parts.next().unwrap_or_default();
    let target = request_parts.next().unwrap_or_default();
    let version = request_parts.next().unwrap_or_default();
    if method != "GET"
        || version != "HTTP/1.1"
        || request_parts.next().is_some()
        || !target.starts_with('/')
        || target.starts_with("//")
    {
        return Err(AuthError::new(
            "AUTH_LOOPBACK_INVALID",
            "OAuth loopback 요청 line이 올바르지 않습니다.",
        ));
    }

    let expected_host = format!(
        "{}:{}",
        expected_redirect
            .host_str()
            .ok_or_else(|| AuthError::new("AUTH_LOOPBACK_INVALID", "호스트가 없습니다."))?,
        expected_redirect
            .port()
            .ok_or_else(|| AuthError::new("AUTH_LOOPBACK_INVALID", "Loopback port가 없습니다."))?
    );
    let mut host = None;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            return Err(AuthError::new(
                "AUTH_LOOPBACK_INVALID",
                "OAuth loopback header 형식이 올바르지 않습니다.",
            ));
        };
        if name.eq_ignore_ascii_case("host") && host.replace(value.trim()).is_some() {
            return Err(AuthError::new(
                "AUTH_LOOPBACK_INVALID",
                "OAuth loopback Host header가 중복됩니다.",
            ));
        }
    }
    if host != Some(expected_host.as_str()) {
        return Err(AuthError::new(
            "AUTH_LOOPBACK_INVALID",
            "OAuth loopback Host header가 일치하지 않습니다.",
        ));
    }

    expected_redirect.join(target).map_err(|_| {
        AuthError::new(
            "AUTH_LOOPBACK_INVALID",
            "OAuth loopback target URL이 올바르지 않습니다.",
        )
    })
}

fn write_loopback_response(stream: &mut TcpStream, success: bool) {
    let (status, body) = if success {
        (
            "200 OK",
            "<!doctype html><meta charset=utf-8><title>Egoverse</title><p>로그인이 완료되었습니다. 이 창을 닫아도 됩니다.</p>",
        )
    } else {
        (
            "400 Bad Request",
            "<!doctype html><meta charset=utf-8><title>Egoverse</title><p>로그인을 완료하지 못했습니다. 런처에서 다시 시도해 주세요.</p>",
        )
    };
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Security-Policy: default-src 'none'; style-src 'none'; img-src 'none'; frame-ancestors 'none'\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

async fn capture_authorization_code_external(
    app: &tauri::AppHandle,
    client_id: &str,
    registered_redirect_uri: &str,
    cancelled: Arc<AtomicBool>,
) -> Result<AuthGrant, AuthError> {
    let registered_redirect = Url::parse(registered_redirect_uri)
        .map_err(|error| AuthError::new("AUTH_REDIRECT_INVALID", error.to_string()))?;
    if !is_external_loopback_redirect(&registered_redirect) {
        return Err(AuthError::new(
            "AUTH_REDIRECT_INVALID",
            "외부 브라우저 로그인에는 등록된 http://localhost 또는 http://127.0.0.1 주소가 필요합니다.",
        ));
    }

    let (listeners, port) = bind_loopback(&registered_redirect)?;
    let mut redirect_url = registered_redirect.clone();
    redirect_url.set_port(Some(port)).map_err(|_| {
        AuthError::new(
            "AUTH_REDIRECT_INVALID",
            "Loopback port를 설정하지 못했습니다.",
        )
    })?;

    let code_verifier = create_code_verifier();
    let oauth_state = create_oauth_state();
    let mut auth_url =
        Url::parse("https://login.microsoftonline.com/consumers/oauth2/v2.0/authorize")
            .map_err(|error| AuthError::new("AUTH_URL_INVALID", error.to_string()))?;
    auth_url
        .query_pairs_mut()
        .append_pair("client_id", client_id)
        .append_pair("response_type", "code")
        .append_pair("redirect_uri", redirect_url.as_str())
        .append_pair("response_mode", "query")
        .append_pair("scope", "XboxLive.signin offline_access")
        .append_pair("prompt", "select_account")
        .append_pair("state", &oauth_state)
        .append_pair("code_challenge", &create_code_challenge(&code_verifier))
        .append_pair("code_challenge_method", "S256");

    check_sign_in_cancelled(&cancelled)?;
    app.opener()
        .open_url(auth_url.as_str(), None::<&str>)
        .map_err(|error| AuthError::new("AUTH_BROWSER_OPEN_FAILED", error.to_string()))?;

    tauri::async_runtime::spawn_blocking(move || {
        receive_loopback_callback(
            &listeners,
            &redirect_url,
            &oauth_state,
            &code_verifier,
            &cancelled,
        )
    })
    .await
    .map_err(|error| AuthError::new("AUTH_TASK_FAILED", error.to_string()))?
}

fn bind_loopback(registered: &Url) -> Result<(Vec<TcpListener>, u16), AuthError> {
    let bind_error =
        |error: io::Error| AuthError::new("AUTH_LOOPBACK_BIND_FAILED", error.to_string());
    // Entra registrations using localhost must keep that exact redirect host.
    // Reserve the same ephemeral port on both loopback addresses before opening the browser.
    for _ in 0..8 {
        let ipv4 = TcpListener::bind(("127.0.0.1", 0)).map_err(bind_error)?;
        let port = ipv4.local_addr().map_err(bind_error)?.port();
        let mut listeners = vec![ipv4];
        if registered.host_str() == Some("localhost") {
            match TcpListener::bind(("::1", port)) {
                Ok(ipv6) => listeners.push(ipv6),
                Err(e) if e.kind() == io::ErrorKind::AddrInUse => continue,
                Err(e) if e.kind() == io::ErrorKind::AddrNotAvailable => {}
                Err(e) => return Err(bind_error(e)),
            }
        }
        for listener in &listeners {
            listener.set_nonblocking(true).map_err(bind_error)?;
        }
        return Ok((listeners, port));
    }
    Err(AuthError::new(
        "AUTH_LOOPBACK_BIND_FAILED",
        "로그인 응답 포트를 확보하지 못했습니다.",
    ))
}

fn receive_loopback_callback(
    listeners: &[TcpListener],
    redirect_url: &Url,
    state: &str,
    verifier: &str,
    cancelled: &AtomicBool,
) -> Result<AuthGrant, AuthError> {
    let deadline = Instant::now() + SIGN_IN_TIMEOUT;
    loop {
        check_sign_in_cancelled(cancelled)?;
        if Instant::now() >= deadline {
            return Err(sign_in_timeout());
        }
        for listener in listeners {
            let (mut stream, peer) = match listener.accept() {
                Ok(pair) => pair,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
                Err(e) => return Err(AuthError::new("AUTH_LOOPBACK_FAILED", e.to_string())),
            };
            if !peer.ip().is_loopback() {
                continue;
            }
            let result = read_loopback_request(&mut stream)
                .and_then(|request| parse_loopback_request_url(&request, redirect_url))
                .and_then(|target| parse_oauth_callback(&target, redirect_url, state, verifier));
            check_sign_in_cancelled(cancelled)?;
            write_loopback_response(&mut stream, result.is_ok());
            if result.as_ref().is_err_and(|error| {
                !matches!(error.code.as_str(), "AUTH_CANCELLED" | "AUTH_FAILED")
            }) {
                continue;
            }
            return result;
        }
        std::thread::sleep(SIGN_IN_POLL_INTERVAL);
    }
}

enum AuthWindowEvent {
    PageLoaded,
    Finished(Result<AuthGrant, AuthError>),
}

fn wait_for_auth_window(
    events: mpsc::Receiver<AuthWindowEvent>,
    cancelled: &AtomicBool,
    started: Instant,
) -> Result<AuthGrant, AuthError> {
    let mut page_loaded = false;
    loop {
        check_sign_in_cancelled(cancelled)?;
        let timeout = if page_loaded {
            SIGN_IN_TIMEOUT
        } else {
            AUTH_PAGE_LOAD_TIMEOUT
        };
        let remaining = timeout.saturating_sub(started.elapsed());
        match events.recv_timeout(remaining.min(SIGN_IN_POLL_INTERVAL)) {
            Ok(AuthWindowEvent::PageLoaded) => page_loaded = true,
            Ok(AuthWindowEvent::Finished(result)) => return result,
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err(sign_in_cancelled()),
            Err(mpsc::RecvTimeoutError::Timeout) if remaining.is_zero() => {
                return Err(if page_loaded {
                    sign_in_timeout()
                } else {
                    AuthError::new(
                        "AUTH_WINDOW_LOAD_FAILED",
                        "Microsoft 로그인 화면을 불러오지 못했습니다.",
                    )
                });
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
}

async fn capture_authorization_code_webview(
    app: &tauri::AppHandle,
    client_id: &str,
    redirect_uri: &str,
    cancelled: Arc<AtomicBool>,
) -> Result<AuthGrant, AuthError> {
    let code_verifier = create_code_verifier();
    let oauth_state = create_oauth_state();
    let mut auth_url =
        Url::parse("https://login.microsoftonline.com/consumers/oauth2/v2.0/authorize")
            .map_err(|error| AuthError::new("AUTH_URL_INVALID", error.to_string()))?;

    auth_url
        .query_pairs_mut()
        .append_pair("client_id", client_id)
        .append_pair("response_type", "code")
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("response_mode", "query")
        .append_pair("scope", "XboxLive.signin offline_access")
        .append_pair("prompt", "select_account")
        .append_pair("state", &oauth_state)
        .append_pair("code_challenge", &create_code_challenge(&code_verifier))
        .append_pair("code_challenge_method", "S256");

    let (sender, receiver) = mpsc::channel();
    let redirect_url = Url::parse(redirect_uri)
        .map_err(|error| AuthError::new("AUTH_REDIRECT_INVALID", error.to_string()))?;
    let navigation_sender = sender.clone();
    let page_load_sender = sender.clone();
    let auth_data_directory = oauth_webview_data_directory(&create_random_base64url(24))
        .map_err(|error| AuthError::new("AUTH_WINDOW_DATA_FAILED", error))?;

    let auth_window_result =
        WebviewWindowBuilder::new(app, "microsoft-auth", WebviewUrl::External(auth_url))
            .data_directory(auth_data_directory.clone())
            .title("Microsoft Sign-In")
            .inner_size(540.0, 720.0)
            .resizable(true)
            .center()
            .visible(false)
            .on_navigation(move |target_url| {
                if !is_matching_redirect_url(target_url, &redirect_url) {
                    return is_allowed_oauth_webview_navigation(target_url);
                }

                let result =
                    parse_oauth_callback(target_url, &redirect_url, &oauth_state, &code_verifier);

                let _ = navigation_sender.send(AuthWindowEvent::Finished(result));
                false
            })
            .on_page_load(move |_, payload| {
                if matches!(payload.event(), tauri::webview::PageLoadEvent::Finished)
                    && is_allowed_oauth_webview_navigation(payload.url())
                {
                    let _ = page_load_sender.send(AuthWindowEvent::PageLoaded);
                }
            })
            .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny)
            .build();
    let auth_window = match auth_window_result {
        Ok(window) => window,
        Err(error) => {
            remove_oauth_webview_data_in_background(vec![auth_data_directory]);
            return Err(AuthError::new("AUTH_WINDOW_FAILED", error.to_string()));
        }
    };

    auth_window.on_window_event(move |event| {
        if matches!(
            event,
            WindowEvent::Destroyed | WindowEvent::CloseRequested { .. }
        ) {
            let _ = sender.send(AuthWindowEvent::Finished(Err(sign_in_cancelled())));
        }
    });

    let show_result = check_sign_in_cancelled(&cancelled).and_then(|()| {
        auth_window
            .show()
            .map_err(|error| AuthError::new("AUTH_WINDOW_FAILED", error.to_string()))
    });
    let result = match show_result {
        Ok(()) => {
            let started = Instant::now();
            tauri::async_runtime::spawn_blocking(move || {
                wait_for_auth_window(receiver, &cancelled, started)
            })
            .await
            .map_err(|error| AuthError::new("AUTH_TASK_FAILED", error.to_string()))
            .and_then(|result| result)
        }
        Err(error) => Err(error),
    };
    let _ = auth_window.destroy();
    drop(auth_window);
    remove_oauth_webview_data_in_background(vec![auth_data_directory]);
    result
}

async fn capture_authorization_code(
    app: &tauri::AppHandle,
    client_id: &str,
    redirect_uri: &str,
    loopback_redirect_uri: &str,
    prefer_loopback: bool,
    cancelled: Arc<AtomicBool>,
) -> Result<AuthGrant, AuthError> {
    if prefer_loopback {
        return capture_authorization_code_external(
            app,
            client_id,
            loopback_redirect_uri,
            cancelled,
        )
        .await;
    }

    let redirect_url = Url::parse(redirect_uri)
        .map_err(|error| AuthError::new("AUTH_REDIRECT_INVALID", error.to_string()))?;
    if is_external_loopback_redirect(&redirect_url) {
        capture_authorization_code_external(app, client_id, redirect_uri, cancelled).await
    } else {
        match capture_authorization_code_webview(app, client_id, redirect_uri, cancelled.clone())
            .await
        {
            Ok(grant) => Ok(grant),
            Err(error) if should_retry_with_loopback(&error) => {
                capture_authorization_code_external(
                    app,
                    client_id,
                    loopback_redirect_uri,
                    cancelled,
                )
                .await
            }
            Err(error) => Err(error),
        }
    }
}

pub(crate) fn should_retry_with_loopback(error: &AuthError) -> bool {
    matches!(
        error.code.as_str(),
        "AUTH_WINDOW_FAILED" | "AUTH_WINDOW_LOAD_FAILED" | "AUTH_WINDOW_DATA_FAILED"
    )
}

pub(crate) async fn run_sign_in(
    app: &tauri::AppHandle,
    attempt: &SignInAttempt,
) -> Result<Value, AuthError> {
    let app_config =
        load_app_config().map_err(|error| AuthError::new("AUTH_CONFIG_FAILED", error))?;
    let (client_id, redirect_uri) = microsoft_auth_config(&app_config)?;
    let loopback_redirect_uri = microsoft_loopback_redirect_uri(&app_config)?;

    let auth_grant = capture_authorization_code(
        app,
        &client_id,
        &redirect_uri,
        &loopback_redirect_uri,
        cfg!(debug_assertions),
        attempt.cancelled.clone(),
    )
    .await;
    check_sign_in_cancelled(&attempt.cancelled)?;
    let auth_grant = auth_grant?;
    attempt.begin_exchange()?;

    tauri::async_runtime::spawn_blocking(move || {
        let client = auth_http_client()?;
        let microsoft_tokens = exchange_authorization_code(
            &client,
            &client_id,
            &auth_grant.redirect_uri,
            &auth_grant.code,
            &auth_grant.code_verifier,
        )?;
        let microsoft_access_token = string_field(&microsoft_tokens, "access_token")?;
        let refresh_token = microsoft_tokens
            .get("refresh_token")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let minecraft_session =
            exchange_microsoft_tokens_for_minecraft(&client, &microsoft_access_token)?;

        let _mutation_guard = lock_user_config_mutation()
            .map_err(|error| AuthError::new("AUTH_CONFIG_FAILED", error))?;
        let mut user_config = load_or_create_user_config()
            .map_err(|error| AuthError::new("AUTH_CONFIG_FAILED", error))?;
        let previous = user_config.clone();
        let session = auth_session_payload(refresh_token, minecraft_session, false);

        set_active_auth_session(&mut user_config, session.clone());

        save_user_config_if_changed(&previous, &user_config)
            .map_err(|error| AuthError::new("AUTH_CONFIG_FAILED", error))?;

        Ok(json!({
            "ok": true,
            "session": {
                "signedIn": true,
                "playerName": session.get("playerName").cloned().unwrap_or(Value::Null),
                "profileId": session.get("profileId").cloned().unwrap_or(Value::Null),
                "expiresAt": session.get("expiresAt").cloned().unwrap_or(Value::Null),
                "source": "microsoft"
            }
        }))
    })
    .await
    .map_err(|error| AuthError::new("AUTH_TASK_FAILED", error.to_string()))?
}

pub(crate) fn build_bootstrap_payload() -> Result<Value, String> {
    let app_config = load_app_config()?;
    let server_manifest = load_server_manifest()?;
    let user_config = load_or_create_user_config()?;
    let auth_summary = auth_summary(&user_config);
    let auth_accounts = auth_account_summaries(&user_config);
    let preflight = run_preflight(&auth_summary);
    let settings = user_config
        .get("settings")
        .cloned()
        .unwrap_or_else(|| default_user_config()["settings"].clone());

    Ok(json!({
        "appConfig": app_config_payload(&app_config),
        "backgroundAssets": background_assets(),
        "serverManifest": server_manifest,
        "userConfig": {
            "settings": settings
        },
        "authSummary": auth_summary,
        "authAccounts": auth_accounts,
        "preflight": preflight,
        "fatalError": null
    }))
}

#[cfg(test)]
mod auth_account_tests {
    use super::*;

    #[test]
    fn fresh_sessions_skip_refresh_and_keep_the_loaded_config() {
        let config = json!({"authSession": {
            "profileId": "profile-a",
            "expiresAt": now_ms() + AUTH_REFRESH_MARGIN_MS + 60_000
        }});
        let mut fresh = config.clone();
        assert!(!refresh_auth_session_if_needed(&mut fresh, None).unwrap());
        assert_eq!(fresh, config);

        fresh["authSession"]["expiresAt"] = json!(now_ms());
        let error = refresh_auth_session_if_needed(&mut fresh, None).unwrap_err();
        assert_eq!(error.code, "AUTH_REFRESH_REQUIRED");
    }

    fn test_session(player_name: &str, profile_id: &str, access_token: &str) -> Value {
        json!({
            "source": "microsoft",
            "refreshToken": "refresh-token",
            "accessToken": access_token,
            "playerName": player_name,
            "profileId": profile_id,
            "expiresAt": 1234
        })
    }

    fn refreshed_session(player_name: &str, profile_id: &str) -> Value {
        let mut session = test_session(player_name, profile_id, "refreshed-token");
        session["refreshToken"] = json!("rotated-refresh-token");
        session
    }

    #[test]
    fn a_refresh_updates_the_active_account_and_its_saved_copy() {
        let started = test_session("Alpha", "profile-a", "old-token");
        let refreshed = refreshed_session("Alpha", "profile-a");
        let mut config = json!({"authSession": started, "authAccounts": [started]});

        let session = store_refreshed_session(&mut config, &started, refreshed.clone());

        assert_eq!(session.as_ref(), Some(&refreshed));
        assert_eq!(config["authSession"], refreshed);
        assert_eq!(config["authAccounts"], json!([refreshed]));
    }

    #[test]
    fn a_refresh_keeps_an_account_selected_while_it_was_running() {
        let started = test_session("Alpha", "profile-a", "old-token");
        let selected = test_session("Bravo", "profile-b", "bravo-token");
        let refreshed = refreshed_session("Alpha", "profile-a");
        let mut config = json!({"authSession": selected, "authAccounts": [started, selected]});

        let session = store_refreshed_session(&mut config, &started, refreshed.clone());

        assert_eq!(session.as_ref(), Some(&refreshed));
        assert_eq!(config["authSession"], selected);
        assert_eq!(config["authAccounts"], json!([refreshed, selected]));
    }

    #[test]
    fn a_refresh_never_restores_an_account_removed_while_it_was_running() {
        let started = test_session("Alpha", "profile-a", "old-token");
        let other = test_session("Bravo", "profile-b", "bravo-token");
        for mut config in [
            json!({"authSession": null, "authAccounts": []}),
            json!({"authSession": other, "authAccounts": [other]}),
        ] {
            let before = config.clone();
            let refreshed = refreshed_session("Alpha", "profile-a");
            assert!(store_refreshed_session(&mut config, &started, refreshed).is_none());
            assert_eq!(config, before);
        }
    }

    #[test]
    fn a_refresh_does_not_replace_a_newer_sign_in() {
        let started = test_session("Alpha", "profile-a", "old-token");
        let mut signed_in = test_session("Alpha", "profile-a", "signed-in-token");
        signed_in["refreshToken"] = json!("signed-in-refresh-token");
        let mut config = json!({"authSession": signed_in, "authAccounts": [signed_in]});
        let before = config.clone();
        let refreshed = refreshed_session("Alpha", "profile-a");

        let session = store_refreshed_session(&mut config, &started, refreshed);

        assert_eq!(session, Some(signed_in));
        assert_eq!(config, before);
    }

    #[test]
    fn active_session_upsert_replaces_matching_account_without_duplicates() {
        let mut user_config = json!({
            "authSession": null,
            "authAccounts": [test_session("Alpha", "profile-a", "old-token")]
        });
        let refreshed = test_session("Alpha", "profile-a", "new-token");

        set_active_auth_session(&mut user_config, refreshed.clone());

        assert_eq!(user_config["authSession"], refreshed);
        assert_eq!(user_config["authAccounts"].as_array().unwrap().len(), 1);
        assert_eq!(user_config["authAccounts"][0]["accessToken"], "new-token");
    }

    #[test]
    fn oauth_webview_navigation_uses_exact_https_hosts_and_default_port() {
        for allowed in [
            "https://login.microsoftonline.com/consumers/oauth2/v2.0/authorize",
            "https://login.live.com/oauth20_authorize.srf",
        ] {
            assert!(is_allowed_oauth_webview_navigation(
                &Url::parse(allowed).unwrap()
            ));
        }

        for blocked in [
            "http://login.microsoftonline.com/consumers/oauth2/v2.0/authorize",
            "https://login.microsoftonline.com:444/consumers/oauth2/v2.0/authorize",
            "https://user@login.microsoftonline.com/consumers/oauth2/v2.0/authorize",
            "https://login.microsoftonline.com.evil.example/authorize",
            "https://sub.login.live.com/authorize",
            "custom://login.microsoftonline.com/authorize",
            "https://login.live.com/authorize#fragment",
        ] {
            assert!(
                !is_allowed_oauth_webview_navigation(&Url::parse(blocked).unwrap()),
                "must block {blocked}"
            );
        }
    }

    #[test]
    fn oauth_callback_requires_exact_redirect_state_and_unique_known_parameters() {
        let redirect =
            Url::parse("https://login.microsoftonline.com/common/oauth2/nativeclient").unwrap();
        let valid = Url::parse(
            "https://login.microsoftonline.com/common/oauth2/nativeclient?code=abc&state=state-1&session_state=session-1",
        )
        .unwrap();
        let grant = parse_oauth_callback(&valid, &redirect, "state-1", "verifier")
            .expect("valid callback must pass");
        assert_eq!(grant.code, "abc");
        assert_eq!(grant.redirect_uri, redirect.as_str());

        for blocked in [
            "https://login.microsoftonline.com/common/oauth2/nativeclient?code=abc&state=wrong",
            "https://login.microsoftonline.com/common/oauth2/nativeclient?code=abc&code=def&state=state-1",
            "https://login.microsoftonline.com/common/oauth2/nativeclient?code=abc&state=state-1&extra=value",
            "https://login.microsoftonline.com/common/oauth2/nativeclient?code=abc&state=state-1#fragment",
            "https://login.microsoftonline.com/other?code=abc&state=state-1",
            "https://login.live.com/common/oauth2/nativeclient?code=abc&state=state-1",
        ] {
            let target = Url::parse(blocked).unwrap();
            assert!(
                parse_oauth_callback(&target, &redirect, "state-1", "verifier").is_err(),
                "must block {blocked}"
            );
        }
    }

    #[test]
    fn external_loopback_redirect_and_http_request_are_strict() {
        let registered = Url::parse("http://localhost").unwrap();
        assert!(is_external_loopback_redirect(&registered));
        assert!(is_external_loopback_redirect(
            &Url::parse("http://127.0.0.1").unwrap()
        ));
        for blocked in [
            "http://127.0.0.2",
            "http://localhost:1234",
            "http://localhost/other",
            "https://localhost",
            "http://user@localhost",
        ] {
            assert!(!is_external_loopback_redirect(
                &Url::parse(blocked).unwrap()
            ));
        }

        let redirect = Url::parse("http://localhost:54321").unwrap();
        let request = b"GET /?code=abc&state=state-1 HTTP/1.1\r\nHost: localhost:54321\r\nConnection: close\r\n\r\n";
        let target = parse_loopback_request_url(request, &redirect)
            .expect("valid loopback request must pass");
        let grant = parse_oauth_callback(&target, &redirect, "state-1", "verifier")
            .expect("valid loopback callback must pass");
        assert_eq!(grant.redirect_uri, redirect.as_str());

        for blocked in [
            b"POST /?code=abc&state=state-1 HTTP/1.1\r\nHost: localhost:54321\r\n\r\n".as_slice(),
            b"GET //evil.example/callback HTTP/1.1\r\nHost: localhost:54321\r\n\r\n".as_slice(),
            b"GET /?code=abc&state=state-1 HTTP/1.1\r\nHost: localhost:1\r\n\r\n".as_slice(),
            b"GET /?code=abc&state=state-1 HTTP/1.1\r\nHost: localhost:54321\r\nHost: localhost:54321\r\n\r\n".as_slice(),
        ] {
            assert!(parse_loopback_request_url(blocked, &redirect).is_err());
        }
    }

    #[test]
    fn stray_loopback_requests_do_not_cancel_login() {
        let mut redirect = Url::parse("http://127.0.0.1").unwrap();
        let (listeners, port) = bind_loopback(&redirect).unwrap();
        redirect.set_port(Some(port)).unwrap();
        let cancelled = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                for path in [
                    "/favicon.ico",
                    "/?state=wrong&code=x",
                    "/?state=known&code=ok",
                ] {
                    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
                    write!(
                        stream,
                        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"
                    )
                    .unwrap();
                    stream
                        .set_read_timeout(Some(Duration::from_secs(3)))
                        .unwrap();
                    let mut reply = String::new();
                    stream.read_to_string(&mut reply).unwrap();
                    assert!(!reply.contains("known"));
                }
            });
            let grant =
                receive_loopback_callback(&listeners, &redirect, "known", "verifier", &cancelled)
                    .unwrap();
            assert_eq!(grant.code, "ok");
            assert_eq!(grant.code_verifier, "verifier");
        });
    }

    #[test]
    fn loopback_retry_is_limited_to_webview_infrastructure_failures() {
        for code in [
            "AUTH_WINDOW_FAILED",
            "AUTH_WINDOW_LOAD_FAILED",
            "AUTH_WINDOW_DATA_FAILED",
        ] {
            assert!(should_retry_with_loopback(&AuthError::new(code, "failed")));
        }

        for code in ["AUTH_CANCELLED", "AUTH_STATE_MISMATCH", "AUTH_FAILED"] {
            assert!(!should_retry_with_loopback(&AuthError::new(code, "failed")));
        }
    }

    #[test]
    fn closing_auth_window_finishes_sign_in_even_before_the_page_loads() {
        for page_loaded in [false, true] {
            let (sender, events) = mpsc::channel();
            if page_loaded {
                sender.send(AuthWindowEvent::PageLoaded).unwrap();
            }
            sender
                .send(AuthWindowEvent::Finished(Err(sign_in_cancelled())))
                .unwrap();

            let error =
                wait_for_auth_window(events, &AtomicBool::new(false), Instant::now()).unwrap_err();
            assert_eq!(error.code, "AUTH_CANCELLED");
            assert!(!should_retry_with_loopback(&error));
        }
    }

    #[test]
    fn loaded_auth_window_times_out_when_no_callback_arrives() {
        let (sender, events) = mpsc::channel();
        sender.send(AuthWindowEvent::PageLoaded).unwrap();

        let error = wait_for_auth_window(
            events,
            &AtomicBool::new(false),
            Instant::now() - SIGN_IN_TIMEOUT,
        )
        .unwrap_err();
        assert_eq!(error.code, "AUTH_TIMEOUT");
        assert!(!should_retry_with_loopback(&error));
    }

    #[test]
    fn cancelled_attempt_releases_sign_in_for_retry() {
        let attempt = SignInAttempt::begin().unwrap();
        assert!(SignInAttempt::begin().is_none());

        SignInAttempt::cancel();
        assert_eq!(attempt.begin_exchange().unwrap_err().code, "AUTH_CANCELLED");
        drop(attempt);

        let retry = SignInAttempt::begin().unwrap();
        retry.begin_exchange().unwrap();
        assert!(SignInAttempt::begin().is_none());
    }
}
