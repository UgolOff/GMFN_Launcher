mod browser;
mod ely;
mod minecraft;

pub use ely::{ElyAgent, TwoFactorRequired, ely_sign_in, prepare_ely_agent};
pub(crate) use ely::{YGGDRASIL_ROOT, ely_session};

use crate::library::{Library, LibraryState};
use crate::remote::{self, bytes, json};
use crate::services::{Service, credential, microsoft_login_id};
use crate::storage::lock_file;
use anyhow::{Context, Result, bail, ensure};
use keyring::Entry;
use md5::{Digest, Md5};
use reqwest::StatusCode;
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fs::File;
use std::time::{Duration, Instant, SystemTime};
use uuid::Uuid;

const LOGIN: &str = "https://login.microsoftonline.com/consumers/oauth2/v2.0";
pub(crate) const MINECRAFT: &str = "https://api.minecraftservices.com";
const SCOPE: &str = "XboxLive.SignIn XboxLive.offline_access";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AccountKind {
    Local,
    Ely,
    Microsoft,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub id: Uuid,
    pub name: String,
    pub kind: AccountKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub microsoft_client_id: Option<Uuid>,
    #[serde(default)]
    pub skin: Option<Uuid>,
}

impl Account {
    pub(crate) fn local(name: &str) -> Self {
        Self {
            id: offline_uuid(name),
            name: name.into(),
            kind: AccountKind::Local,
            microsoft_client_id: None,
            skin: None,
        }
    }
}

pub(crate) fn offline_uuid(name: &str) -> Uuid {
    uuid::Builder::from_md5_bytes(Md5::digest(format!("OfflinePlayer:{name}")).into()).into_uuid()
}

impl LibraryState {
    pub fn account(&self, id: Uuid) -> Result<&Account> {
        self.accounts
            .iter()
            .find(|a| a.id == id)
            .context("Профиль не найден")
    }

    pub(crate) fn select_account(&mut self, id: Option<Uuid>) -> Result<()> {
        self.local_nickname = match id {
            Some(id) => {
                let account = self.account(id)?;
                (account.kind == AccountKind::Local).then(|| account.name.clone())
            }
            None => None,
        };
        self.selected_account = id;
        Ok(())
    }

    pub(crate) fn save_account(&mut self, account: Account) -> Result<()> {
        let id = account.id;
        if let Some(a) = self.accounts.iter_mut().find(|a| a.id == id) {
            ensure!(
                a.kind == account.kind,
                "Этот UUID уже принадлежит другому профилю"
            );
            a.name = account.name;
            a.microsoft_client_id = account.microsoft_client_id;
        } else {
            self.accounts.push(account);
        }
        self.select_account(Some(id))
    }
}

impl Library {
    pub fn select_account(&self, id: Uuid) -> Result<()> {
        self.update(|s| s.select_account(Some(id)))
    }

    pub fn remove_account(&self, id: Uuid) -> Result<()> {
        let _lock = account_lock(self, id)?;
        self.update(|s| {
            match s.account(id)?.kind {
                AccountKind::Microsoft => {
                    for entry in [minecraft_credential(self, id)?, credential(self, id)?] {
                        match entry.delete_credential() {
                            Ok(()) | Err(keyring::Error::NoEntry) => (),
                            Err(e) => return Err(e.into()),
                        }
                    }
                }
                AccountKind::Ely => match ely::ely_credential(self, id)?.delete_credential() {
                    Ok(()) | Err(keyring::Error::NoEntry) => (),
                    Err(e) => return Err(e.into()),
                },
                AccountKind::Local => (),
            }
            s.accounts.retain(|a| a.id != id);
            if s.selected_account == Some(id) {
                s.select_account(s.accounts.first().map(|a| a.id))?;
            }
            Ok(())
        })
    }
}

fn account_lock(lib: &Library, id: Uuid) -> Result<File> {
    let file = lock_file(&lib.root().join(format!("account-{id}.lock")))?;
    file.lock()?;
    Ok(file)
}

fn minecraft_credential(lib: &Library, id: Uuid) -> Result<Entry> {
    credential(lib, format_args!("minecraft:{id}"))
}

#[derive(Deserialize)]
struct DeviceCode {
    device_code: String,
    user_code: String,
    verification_uri: String,
    expires_in: u64,
    interval: Option<u64>,
}

#[derive(Deserialize)]
struct Tokens {
    access_token: String,
    refresh_token: Option<String>,
}

#[derive(Deserialize, Serialize)]
pub struct Texture {
    pub id: Uuid,
    pub state: String,
    pub url: String,
    pub variant: Option<String>,
    pub alias: Option<String>,
}

#[derive(Deserialize, Serialize)]
pub struct MinecraftProfile {
    pub id: Uuid,
    pub name: String,
    pub skins: Vec<Texture>,
    pub capes: Vec<Texture>,
}

pub(crate) struct OnlineSession {
    pub client: Client,
    pub credentials: MinecraftCredentials,
    pub profile: MinecraftProfile,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct MinecraftCredentials {
    pub access_token: String,
    pub xuid: String,
    pub client_id: String,
    expires_at: Option<SystemTime>,
}

impl MinecraftCredentials {
    fn cached(entry: &Entry, client_id: &str) -> Option<Self> {
        let token: Self = serde_json::from_slice(&entry.get_secret().ok()?).ok()?;
        let remaining = token.expires_at?.duration_since(SystemTime::now()).ok()?;
        (remaining > Duration::from_secs(60)
            && token.client_id == client_id
            && !token.access_token.is_empty())
        .then_some(token)
    }

    fn cache(&self, entry: &Entry) {
        if self.expires_at.is_some()
            && let Ok(secret) = serde_json::to_vec(self)
            && entry.set_secret(&secret).is_ok()
        {
            return;
        }
        // A failed cache write must not discard a successful sign-in.
        let _ = entry.delete_credential();
    }
}

fn field<'a>(value: &'a Value, pointer: &str) -> Result<&'a str> {
    value
        .pointer(pointer)
        .and_then(Value::as_str)
        .context("Неполный ответ службы входа")
}

fn exchange(
    client: Client,
    client_id: String,
    msa: &str,
    cancelled: &impl Fn() -> bool,
) -> Result<OnlineSession> {
    let xbox_post = |url| {
        client
            .post(url)
            .header("Accept", "application/json")
            .header("x-xbl-contract-version", "1")
    };
    let xbox: Value = json(xbox_post("https://user.auth.xboxlive.com/user/authenticate").json(&json!({
        "Properties": {"AuthMethod":"RPS", "SiteName":"user.auth.xboxlive.com", "RpsTicket":format!("d={msa}")},
        "RelyingParty":"http://auth.xboxlive.com", "TokenType":"JWT"
    }))).context("Не удалось войти в Xbox Live")?;
    let response = xbox_post("https://xsts.auth.xboxlive.com/xsts/authorize")
        .json(&json!({
            "Properties":{"SandboxId":"RETAIL","UserTokens":[field(&xbox,"/Token")?]},
            "RelyingParty":"rp://api.minecraftservices.com/", "TokenType":"JWT"
        }))
        .send()
        .context("Не удалось связаться со службой авторизации Xbox Live")?;
    let status = response.status();
    let body = bytes(response, 128 * 1024)?;
    if !status.is_success() {
        let error = serde_json::from_slice::<Value>(&body)
            .ok()
            .and_then(|v| v["XErr"].as_u64());
        let reason = match error {
            Some(2148916233) => "Создайте профиль Xbox на xbox.com и повторите вход",
            Some(2148916234) => "Войдите на xbox.com и примите условия Xbox",
            Some(2148916235) => "Xbox Live недоступен в регионе аккаунта",
            Some(2148916236) => "Подтвердите возраст в аккаунте Microsoft",
            Some(2148916229 | 2148916237 | 2148916238) => {
                "Проверьте ограничения в семейных настройках Microsoft"
            }
            _ => "Не удалось получить разрешение Xbox Live",
        };
        bail!("{reason} (HTTP {status})");
    }
    let xsts: Value = serde_json::from_slice(&body)?;
    let user_hash = field(&xsts, "/DisplayClaims/xui/0/uhs")?;
    ensure!(
        user_hash == field(&xbox, "/DisplayClaims/xui/0/uhs")?,
        "Xbox Live вернул другой профиль при авторизации"
    );
    let identity = format!("XBL3.0 x={user_hash};{}", field(&xsts, "/Token")?);
    let token = minecraft::login(&client, MINECRAFT, &identity, cancelled)?;
    let expires_at = token
        .expires_in
        .and_then(|seconds| SystemTime::now().checked_add(Duration::from_secs(seconds)));
    let entitlements_path = "/entitlements/license";
    let entitlements: Value = minecraft::response_json(
        client
            .get(format!("{MINECRAFT}{entitlements_path}"))
            .query(&[("requestId", Uuid::new_v4())])
            .bearer_auth(&token.access_token),
        entitlements_path,
        cancelled,
    )
    .context("Не удалось проверить доступ к Minecraft Java Edition")?;
    ensure!(
        entitlements["items"]
            .as_array()
            .is_some_and(|items| items.iter().any(|item| matches!(
                item["name"].as_str(),
                Some("game_minecraft" | "product_minecraft")
            ))),
        "У этого аккаунта нет действующего доступа к Minecraft Java Edition"
    );
    let profile = minecraft_profile(&client, &token.access_token, cancelled)?;
    let xuid = xsts
        .pointer("/DisplayClaims/xui/0/xid")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| token_xuid(&token.access_token))
        .unwrap_or_default();
    Ok(OnlineSession {
        client,
        credentials: MinecraftCredentials {
            access_token: token.access_token,
            client_id,
            xuid,
            expires_at,
        },
        profile,
    })
}

fn minecraft_profile(
    client: &Client,
    access_token: &str,
    cancelled: &impl Fn() -> bool,
) -> Result<MinecraftProfile> {
    let path = "/minecraft/profile";
    minecraft::response_json(
        client
            .get(format!("{MINECRAFT}{path}"))
            .bearer_auth(access_token),
        path,
        cancelled,
    )
    .context("Не удалось получить профиль Minecraft Java")
}

fn token_xuid(token: &str) -> Option<String> {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    let claims: Value =
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(token.split('.').nth(1)?).ok()?).ok()?;
    claims.get("xuid")?.as_str().map(str::to_owned)
}

pub fn device_verification_url(value: &str) -> Result<reqwest::Url> {
    remote::allowed_url(
        value,
        &[
            "microsoft.com",
            "www.microsoft.com",
            "login.microsoftonline.com",
        ],
    )
    .context("Microsoft вернул неизвестный адрес для ввода кода")
}

fn device_tokens(
    client: &Client,
    id: &str,
    prompt: impl FnOnce(&str, &str) -> Result<()>,
    cancelled: &impl Fn() -> bool,
) -> Result<Tokens> {
    let code: DeviceCode = json(
        client
            .post(format!("{LOGIN}/devicecode"))
            .form(&[("client_id", id), ("scope", SCOPE)]),
    )
    .context("Не удалось получить код входа от Microsoft")?;
    ensure!(
        !code.device_code.is_empty() && !code.user_code.is_empty() && code.expires_in > 0,
        "Microsoft не вернул действующий код входа"
    );
    let uri = device_verification_url(&code.verification_uri)?;
    let deadline = Instant::now() + Duration::from_secs(code.expires_in.min(1800));
    ensure!(!cancelled(), "Вход отменён");
    prompt(uri.as_str(), &code.user_code)?;
    let mut interval = code.interval.unwrap_or(5).max(1);
    loop {
        for _ in 0..interval {
            ensure!(!cancelled(), "Вход отменён");
            ensure!(Instant::now() < deadline, "Код истёк. Начните вход заново");
            std::thread::sleep(Duration::from_secs(1));
        }
        ensure!(!cancelled(), "Вход отменён");
        let remaining = deadline.saturating_duration_since(Instant::now());
        ensure!(!remaining.is_zero(), "Код истёк. Начните вход заново");
        let result = client
            .post(format!("{LOGIN}/token"))
            .timeout(remaining.min(Duration::from_secs(20)))
            .form(&[
                ("client_id", id),
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ("device_code", &code.device_code),
            ])
            .send();
        let response = match result {
            Err(e) if e.is_timeout() => {
                interval = interval.saturating_mul(2);
                continue;
            }
            other => other?,
        };
        let success = response.status().is_success();
        let body = bytes(response, 128 * 1024)?;
        if success {
            return Ok(serde_json::from_slice(&body)?);
        }
        let error: Value = serde_json::from_slice(&body)?;
        match error["error"].as_str() {
            Some("authorization_pending") => (),
            Some("slow_down") => interval = interval.saturating_add(5),
            Some("authorization_declined" | "access_denied") => bail!("Вход отменён в браузере"),
            Some("expired_token") => bail!("Код истёк. Начните вход заново"),
            _ => bail!("Microsoft отклонил запрос входа"),
        }
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LoginMethod {
    Browser,
    DeviceCode,
}

/// Device-code entry point for callers which present the short code themselves.
pub fn sign_in(
    lib: &Library,
    prompt: impl FnOnce(&str) -> Result<()>,
    cancelled: impl Fn() -> bool,
) -> Result<()> {
    microsoft_sign_in(
        lib,
        LoginMethod::DeviceCode,
        |_| Ok(()),
        |_, code| prompt(code),
        cancelled,
    )
}

pub fn microsoft_sign_in(
    lib: &Library,
    method: LoginMethod,
    open_browser: impl FnOnce(&str) -> Result<()>,
    show_code: impl FnOnce(&str, &str) -> Result<()>,
    cancelled: impl Fn() -> bool,
) -> Result<()> {
    let client_id = microsoft_login_id()?;
    let id = client_id.to_string();
    let client = remote::client()?;
    ensure!(!cancelled(), "Вход отменён");
    let tokens: Tokens = match method {
        LoginMethod::Browser => {
            let grant = browser::authorize(&id, open_browser, &cancelled)?;
            ensure!(!cancelled(), "Вход отменён");
            json(client.post(format!("{LOGIN}/token")).form(&grant))
                .context("Microsoft не принял код авторизации приложения")?
        }
        LoginMethod::DeviceCode => device_tokens(&client, &id, show_code, &cancelled)?,
    };
    let refresh = tokens
        .refresh_token
        .filter(|token| !token.is_empty())
        .context("Microsoft не вернул токен обновления")?;
    ensure!(!cancelled(), "Вход отменён");
    let session = exchange(client, id, &tokens.access_token, &cancelled)?;
    let profile = session.profile;
    let _lock = account_lock(lib, profile.id)?;
    let entry = credential(lib, profile.id)?;
    let mut replaced_secret = None;
    let saved = lib.update(|s| {
        ensure!(!cancelled(), "Вход отменён");
        s.save_account(Account {
            id: profile.id,
            name: profile.name,
            kind: AccountKind::Microsoft,
            microsoft_client_id: Some(client_id),
            skin: None,
        })?;
        let previous = match entry.get_secret() {
            Ok(secret) => Some(secret),
            Err(keyring::Error::NoEntry) => None,
            Err(e) => return Err(e.into()),
        };
        entry.set_secret(refresh.as_bytes())?;
        replaced_secret = Some(previous);
        Ok(())
    });
    if saved.is_err()
        && let Some(previous) = replaced_secret
    {
        match previous {
            Some(secret) => entry.set_secret(&secret),
            None => entry.delete_credential(),
        }
        .context("Не удалось восстановить учётные данные после ошибки сохранения профиля")?;
    }
    saved?;
    if let Ok(cache) = minecraft_credential(lib, profile.id) {
        session.credentials.cache(&cache);
    }
    Ok(())
}

pub(crate) fn online_session(lib: &Library, id: Uuid) -> Result<OnlineSession> {
    let _lock = account_lock(lib, id)?;
    let state = lib.state()?;
    let account = state.account(id)?;
    ensure!(
        account.kind == AccountKind::Microsoft,
        "Требуется аккаунт Microsoft"
    );
    let entry = credential(lib, id)?;
    let refresh = String::from_utf8(
        entry
            .get_secret()
            .context("Войдите в аккаунт Microsoft повторно")?,
    )?;
    let client = remote::client()?;
    // Older accounts stored the OAuth client ID once per library instead of per account.
    let app = match account.microsoft_client_id {
        Some(client_id) => client_id.to_string(),
        None => Service::Microsoft.value(lib)?,
    };
    let cache = minecraft_credential(lib, id).ok();
    if let Some(entry) = &cache
        && let Some(credentials) = MinecraftCredentials::cached(entry, &app)
    {
        match minecraft_profile(&client, &credentials.access_token, &|| false) {
            Ok(profile) => {
                ensure!(
                    profile.id == id,
                    "Microsoft вернул другой профиль Minecraft"
                );
                return Ok(OnlineSession {
                    client,
                    credentials,
                    profile,
                });
            }
            Err(error)
                if error
                    .downcast_ref::<reqwest::Error>()
                    .and_then(reqwest::Error::status)
                    == Some(StatusCode::UNAUTHORIZED) =>
            {
                let _ = entry.delete_credential();
            }
            Err(error) => return Err(error),
        }
    }
    let tokens: Tokens = json(client.post(format!("{LOGIN}/token")).form(&[
        ("client_id", app.as_str()),
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh.as_str()),
    ]))
    .context("Не удалось обновить сессию Microsoft; проверьте сеть или войдите заново")?;
    if let Some(rotated) = tokens.refresh_token {
        entry.set_secret(rotated.as_bytes())?;
    }
    let session = exchange(client, app, &tokens.access_token, &|| false)?;
    ensure!(
        session.profile.id == id,
        "Microsoft вернул другой профиль Minecraft"
    );
    if let Some(entry) = cache {
        session.credentials.cache(&entry);
    }
    Ok(session)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_minecraft_token_is_bound_to_its_app_and_expiry() {
        let entry = Entry::new_with_credential(Box::new(keyring::mock::MockCredential::default()));
        let mut credentials = MinecraftCredentials {
            access_token: "minecraft-token".into(),
            client_id: "test-app".into(),
            xuid: "test-xuid".into(),
            expires_at: Some(SystemTime::now() + Duration::from_secs(300)),
        };
        credentials.cache(&entry);
        let cached = MinecraftCredentials::cached(&entry, "test-app").unwrap();
        assert_eq!(cached.access_token, credentials.access_token);
        assert_eq!(cached.xuid, credentials.xuid);
        assert!(MinecraftCredentials::cached(&entry, "other-app").is_none());

        credentials.expires_at = Some(SystemTime::now());
        credentials.cache(&entry);
        assert!(MinecraftCredentials::cached(&entry, "test-app").is_none());

        credentials.expires_at = None;
        credentials.cache(&entry);
        assert!(matches!(entry.get_secret(), Err(keyring::Error::NoEntry)));
    }

    #[test]
    fn signing_in_again_binds_a_legacy_profile_to_its_client_and_keeps_its_skin() -> Result<()> {
        let id = Uuid::new_v4();
        let skin = Uuid::new_v4();
        let legacy: Account = serde_json::from_value(json!({
            "id": id, "name": "Steve", "kind": "microsoft", "skin": skin
        }))?;
        assert!(legacy.microsoft_client_id.is_none());
        let client_id = Uuid::new_v4();
        let mut state = LibraryState::default();
        state.save_account(legacy)?;
        state.save_account(Account {
            id,
            name: "Alex".into(),
            kind: AccountKind::Microsoft,
            microsoft_client_id: Some(client_id),
            skin: None,
        })?;
        let saved: LibraryState = serde_json::from_slice(&serde_json::to_vec(&state)?)?;
        assert_eq!(saved.accounts.len(), 1);
        assert_eq!(saved.selected_account, Some(id));
        let account = saved.account(id)?;
        assert_eq!(account.microsoft_client_id, Some(client_id));
        assert_eq!(account.skin, Some(skin));
        assert_eq!(account.name, "Alex");
        Ok(())
    }
}
