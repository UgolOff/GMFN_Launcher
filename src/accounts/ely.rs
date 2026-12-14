use super::{Account, AccountKind, account_lock};
use crate::library::Library;
use crate::remote::{self, allowed_url, bytes, identifier, json, success};
use crate::services::credential;
use crate::storage::{lock_file, replace_file};
use anyhow::{Context, Result, anyhow, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use keyring::Entry;
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json as json_value};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;
use uuid::Uuid;

const AUTHSERVER: &str = "https://authserver.ely.by/auth";
pub(crate) const YGGDRASIL_ROOT: &str = "https://account.ely.by/api/authlib-injector";
const INJECTOR_LATEST: &str = "https://authlib-injector.yushi.moe/artifact/latest.json";
const MAX_INJECTOR_BYTES: u64 = 8 * 1024 * 1024;
const YGGDRASIL_TTL: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug)]
pub struct TwoFactorRequired;

impl std::fmt::Display for TwoFactorRequired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("На аккаунте Ely.by включена двухфакторная защита — введите одноразовый код")
    }
}

impl std::error::Error for TwoFactorRequired {}

#[derive(Serialize, Deserialize)]
struct ElySecret {
    access_token: String,
    client_token: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SelectedProfile {
    id: String,
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AuthResponse {
    access_token: String,
    client_token: String,
    selected_profile: SelectedProfile,
}

pub(crate) struct ElySession {
    pub access_token: String,
    pub name: String,
}

pub struct ElyAgent {
    pub jar: PathBuf,
    pub prefetched: String,
}

#[derive(Serialize, Deserialize)]
struct CachedAgent {
    file_name: String,
    sha256: String,
}

#[derive(Deserialize)]
struct InjectorArtifact {
    download_url: String,
    checksums: InjectorChecksums,
}

#[derive(Deserialize)]
struct InjectorChecksums {
    sha256: String,
}

pub(super) fn ely_credential(lib: &Library, id: Uuid) -> Result<Entry> {
    credential(lib, format_args!("ely:{id}"))
}

fn parse_auth_error(status: StatusCode, body: &[u8], had_totp: bool) -> anyhow::Error {
    let parsed = serde_json::from_slice::<Value>(body).ok();
    let message = parsed
        .as_ref()
        .and_then(|v| v["errorMessage"].as_str())
        .map(str::trim);
    match message {
        Some("Account protected with two factor auth.") => TwoFactorRequired.into(),
        Some(msg) if msg.contains("Invalid credentials") => {
            if had_totp {
                anyhow!("Неверный одноразовый код 2FA, логин или пароль Ely.by")
            } else {
                anyhow!("Неверный ник/E-mail или пароль Ely.by")
            }
        }
        _ if status == StatusCode::TOO_MANY_REQUESTS => {
            anyhow!("Слишком много попыток входа в Ely.by. Подождите минуту и повторите")
        }
        Some(msg) if !msg.is_empty() => anyhow!("Ely.by отклонил вход: {msg}"),
        _ => anyhow!("Служба авторизации Ely.by вернула HTTP {status}"),
    }
}

pub fn ely_sign_in(lib: &Library, login: &str, password: &str, totp: Option<&str>) -> Result<()> {
    let login = login.trim();
    ensure!(
        !login.is_empty(),
        "Введите ник или E-mail от аккаунта Ely.by"
    );
    ensure!(!password.is_empty(), "Введите пароль от аккаунта Ely.by");
    let totp = totp.map(str::trim).filter(|code| !code.is_empty());
    let combined = match totp {
        Some(code) => format!("{password}:{code}"),
        None => password.to_owned(),
    };
    let client_token = Uuid::new_v4().simple().to_string();
    let client = remote::client()?;
    let response = client
        .post(format!("{AUTHSERVER}/authenticate"))
        .json(&json_value!({
            "username": login,
            "password": combined,
            "clientToken": client_token,
            "requestUser": false,
        }))
        .send()
        .context("Не удалось связаться с сервером авторизации Ely.by")?;
    let status = response.status();
    let body = bytes(response, 128 * 1024)?;
    if !status.is_success() {
        return Err(parse_auth_error(status, &body, totp.is_some()));
    }
    let auth: AuthResponse =
        serde_json::from_slice(&body).context("Некорректный ответ сервера Ely.by")?;
    ensure!(
        !auth.access_token.is_empty() && !auth.selected_profile.name.is_empty(),
        "Ely.by вернул неполные данные профиля"
    );
    let profile_id = Uuid::parse_str(&auth.selected_profile.id)
        .context("Ely.by вернул некорректный UUID профиля")?;
    let secret = serde_json::to_vec(&ElySecret {
        access_token: auth.access_token,
        client_token: auth.client_token,
    })?;
    let _lock = account_lock(lib, profile_id)?;
    let entry = ely_credential(lib, profile_id)?;
    let mut replaced_secret = None;
    let saved = lib.update(|s| {
        s.save_account(Account {
            id: profile_id,
            name: auth.selected_profile.name,
            kind: AccountKind::Ely,
            microsoft_client_id: None,
            skin: None,
        })?;
        let previous = match entry.get_secret() {
            Ok(old) => Some(old),
            Err(keyring::Error::NoEntry) => None,
            Err(e) => return Err(e.into()),
        };
        entry.set_secret(&secret)?;
        replaced_secret = Some(previous);
        Ok(())
    });
    if saved.is_err()
        && let Some(previous) = replaced_secret
    {
        match previous {
            Some(old) => entry.set_secret(&old),
            None => entry.delete_credential(),
        }
        .context("Не удалось восстановить учётные данные Ely.by после ошибки сохранения")?;
    }
    saved
}

pub(crate) fn ely_session(lib: &Library, id: Uuid) -> Result<ElySession> {
    let _lock = account_lock(lib, id)?;
    let state = lib.state()?;
    let account = state.account(id)?;
    ensure!(account.kind == AccountKind::Ely, "Требуется профиль Ely.by");
    let entry = ely_credential(lib, id)?;
    let secret: ElySecret = serde_json::from_slice(
        &entry
            .get_secret()
            .context("Войдите в аккаунт Ely.by повторно")?,
    )
    .context("Повреждены учётные данные Ely.by; войдите повторно")?;
    ensure!(
        !secret.access_token.is_empty() && !secret.client_token.is_empty(),
        "Войдите в аккаунт Ely.by повторно"
    );
    let client = remote::client()?;
    let check = client
        .post(format!("{AUTHSERVER}/validate"))
        .timeout(Duration::from_secs(10))
        .json(&json_value!({ "accessToken": secret.access_token }))
        .send();
    match check {
        Ok(response) if response.status().is_success() => {
            return Ok(ElySession {
                access_token: secret.access_token,
                name: account.name.clone(),
            });
        }
        Err(error) if error.is_connect() || error.is_timeout() => {
            // Allow offline singleplayer launches with the already stored Ely.by profile.
            return Ok(ElySession {
                access_token: secret.access_token,
                name: account.name.clone(),
            });
        }
        Ok(_) => (),
        Err(error) => return Err(error).context("Ошибка проверки сессии Ely.by"),
    }

    let response = client
        .post(format!("{AUTHSERVER}/refresh"))
        .json(&json_value!({
            "accessToken": secret.access_token,
            "clientToken": secret.client_token,
            "requestUser": false,
        }))
        .send()
        .context("Не удалось обновить сессию Ely.by; проверьте сеть или войдите заново")?;
    if !response.status().is_success() {
        bail!("Сессия Ely.by истекла. Войдите в аккаунт Ely.by повторно");
    }
    let refreshed: AuthResponse = serde_json::from_slice(&bytes(response, 128 * 1024)?)
        .context("Некорректный ответ обновления сессии Ely.by")?;
    let refreshed_id = Uuid::parse_str(&refreshed.selected_profile.id)
        .context("Ely.by вернул некорректный UUID при обновлении сессии")?;
    ensure!(
        refreshed_id == id && !refreshed.access_token.is_empty(),
        "Ely.by вернул другой профиль при обновлении сессии"
    );
    let updated = ElySecret {
        access_token: refreshed.access_token,
        client_token: refreshed.client_token,
    };
    entry.set_secret(&serde_json::to_vec(&updated)?)?;
    let name = refreshed.selected_profile.name;
    if !name.is_empty() && name != account.name {
        let name_copy = name.clone();
        let _ = lib.update(|s| {
            if let Some(saved) = s.accounts.iter_mut().find(|a| a.id == id) {
                saved.name = name_copy;
            }
            Ok(())
        });
    }
    Ok(ElySession {
        access_token: updated.access_token,
        name: if name.is_empty() {
            account.name.clone()
        } else {
            name
        },
    })
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn verified_cached_jar(dir: &Path) -> Option<PathBuf> {
    let meta: CachedAgent = serde_json::from_slice(&fs::read(dir.join("agent.json")).ok()?).ok()?;
    let file_name = identifier(&meta.file_name).ok()?;
    if !file_name.ends_with(".jar")
        || meta.sha256.len() != 64
        || !meta.sha256.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    let path = dir.join(file_name);
    let data = bytes(fs::File::open(&path).ok()?, MAX_INJECTOR_BYTES).ok()?;
    (sha256_hex(&data) == meta.sha256.to_ascii_lowercase()).then_some(path)
}

fn valid_yggdrasil_metadata(raw: &[u8]) -> bool {
    serde_json::from_slice::<Value>(raw)
        .ok()
        .is_some_and(|v| v["skinDomains"].is_array() && v["signaturePublickey"].is_string())
}

fn load_or_refresh_yggdrasil(dir: &Path, client: &reqwest::blocking::Client) -> Result<Vec<u8>> {
    let path = dir.join("yggdrasil.json");
    let fresh = fs::metadata(&path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < YGGDRASIL_TTL);
    if fresh
        && let Ok(cached) = fs::read(&path)
        && valid_yggdrasil_metadata(&cached)
    {
        return Ok(cached);
    }
    match client
        .get(YGGDRASIL_ROOT)
        .timeout(Duration::from_secs(12))
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
    {
        Ok(response) => {
            let data = bytes(response, 64 * 1024)?;
            ensure!(
                valid_yggdrasil_metadata(&data),
                "Ely.by вернул некорректные метаданные скинов"
            );
            replace_file(&path, |f| Ok(f.write_all(&data)?))?;
            Ok(data)
        }
        Err(error) => {
            if let Ok(cached) = fs::read(&path)
                && valid_yggdrasil_metadata(&cached)
            {
                return Ok(cached);
            }
            Err(error).context("Не удалось получить параметры скинов Ely.by")
        }
    }
}

pub fn prepare_ely_agent(data_root: &Path) -> Result<ElyAgent> {
    let dir = data_root.join("cache").join("elyby");
    fs::create_dir_all(&dir)?;
    let lock = lock_file(&dir.join("elyby.lock"))?;
    lock.lock()?;
    let client = remote::client()?;
    let jar = match verified_cached_jar(&dir) {
        Some(path) => path,
        None => {
            let meta: InjectorArtifact = json(client.get(INJECTOR_LATEST))
                .context("Не удалось получить сведения об authlib-injector для Ely.by")?;
            let expected = meta.checksums.sha256.trim().to_ascii_lowercase();
            ensure!(
                expected.len() == 64 && expected.bytes().all(|b| b.is_ascii_hexdigit()),
                "Некорректная контрольная сумма authlib-injector"
            );
            let url = allowed_url(&meta.download_url, &["authlib-injector.yushi.moe"])?;
            let file_name = identifier(
                url.path_segments()
                    .and_then(Iterator::last)
                    .unwrap_or_default(),
            )?
            .to_owned();
            ensure!(
                file_name.ends_with(".jar"),
                "Ожидался JAR-файл authlib-injector"
            );
            let data = bytes(
                success(client.get(url))
                    .context("Не удалось скачать библиотеку скинов authlib-injector")?,
                MAX_INJECTOR_BYTES,
            )?;
            ensure!(
                sha256_hex(&data) == expected,
                "Не совпал SHA-256 загруженного authlib-injector"
            );
            let jar_path = dir.join(&file_name);
            replace_file(&jar_path, |f| Ok(f.write_all(&data)?))?;
            let record = CachedAgent {
                file_name,
                sha256: expected,
            };
            replace_file(&dir.join("agent.json"), |f| {
                serde_json::to_writer(f, &record)?;
                Ok(())
            })?;
            jar_path
        }
    };
    let yggdrasil = load_or_refresh_yggdrasil(&dir, &client)?;
    Ok(ElyAgent {
        jar,
        prefetched: STANDARD.encode(yggdrasil),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn two_factor_and_invalid_credentials_produce_distinct_errors() {
        let two_factor = parse_auth_error(
            StatusCode::UNAUTHORIZED,
            br#"{"error":"ForbiddenOperationException","errorMessage":"Account protected with two factor auth."}"#,
            false,
        );
        assert!(two_factor.is::<TwoFactorRequired>());

        let wrong_pass = parse_auth_error(
            StatusCode::UNAUTHORIZED,
            br#"{"error":"ForbiddenOperationException","errorMessage":"Invalid credentials. Invalid email or password."}"#,
            false,
        );
        assert!(!wrong_pass.is::<TwoFactorRequired>());
        assert!(wrong_pass.to_string().contains("пароль"));

        let wrong_totp = parse_auth_error(
            StatusCode::UNAUTHORIZED,
            br#"{"error":"ForbiddenOperationException","errorMessage":"Invalid credentials. Invalid email or password."}"#,
            true,
        );
        assert!(wrong_totp.to_string().contains("2FA"));
    }

    #[test]
    fn cached_injector_requires_matching_sha256() -> Result<()> {
        let dir = tempdir()?;
        let payload = b"fake-jar-bytes";
        let hash = sha256_hex(payload);
        fs::write(dir.path().join("authlib-injector-1.2.8.jar"), payload)?;
        fs::write(
            dir.path().join("agent.json"),
            serde_json::to_vec(&CachedAgent {
                file_name: "authlib-injector-1.2.8.jar".into(),
                sha256: hash,
            })?,
        )?;
        assert_eq!(
            verified_cached_jar(dir.path()),
            Some(dir.path().join("authlib-injector-1.2.8.jar"))
        );

        fs::write(dir.path().join("authlib-injector-1.2.8.jar"), b"tampered")?;
        assert!(verified_cached_jar(dir.path()).is_none());
        Ok(())
    }
}
