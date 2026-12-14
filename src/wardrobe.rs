use crate::accounts::{Account, AccountKind, MINECRAFT, MinecraftProfile, online_session};
use crate::library::{Library, LibraryState};
use crate::remote::{allowed_url, bytes, client, success};
use crate::storage::replace_file;
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::blocking::multipart::{Form, Part};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::io::{Cursor, Write};
use std::time::Duration;
use uuid::Uuid;

const MAX_PNG: u64 = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Model {
    Classic,
    Slim,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SavedSkin {
    pub id: Uuid,
    pub name: String,
    pub model: Model,
}

const STARTER_SKINS: [(Uuid, &str, Model, &[u8]); 2] = [
    (
        Uuid::from_u128(0x624281fed44d43a6a04e0168051ed8e1),
        "Таёжный следопыт",
        Model::Classic,
        include_bytes!("../assets/skins/taiga.png"),
    ),
    (
        Uuid::from_u128(0xb96cced461cc4848a3c3c0db04144721),
        "Полярная лётчица",
        Model::Slim,
        include_bytes!("../assets/skins/polar.png"),
    ),
];

#[derive(Serialize)]
pub struct Wardrobe {
    pub account: Option<Account>,
    pub skins: Vec<SavedSkin>,
}

fn collection(state: &LibraryState) -> impl Iterator<Item = SavedSkin> + '_ {
    STARTER_SKINS
        .iter()
        .map(|&(id, name, model, _)| SavedSkin {
            id,
            name: name.into(),
            model,
        })
        .chain(state.skins.iter().cloned())
}

pub fn wardrobe(lib: &Library, account_id: Option<Uuid>) -> Result<Wardrobe> {
    let state = lib.state()?;
    let account = match account_id {
        Some(id) => {
            let account = state.account(id)?.clone();
            ensure!(
                account.kind == AccountKind::Microsoft,
                "Гардероб доступен только для лицензионных аккаунтов Microsoft"
            );
            Some(account)
        }
        None => None,
    };
    Ok(Wardrobe {
        account,
        skins: collection(&state).collect(),
    })
}

fn check_skin(data: &[u8], model: Model) -> Result<()> {
    ensure!(
        data.len() as u64 <= MAX_PNG,
        "Скин должен быть не больше 1 МиБ"
    );
    let mut png = png::Decoder::new(Cursor::new(data))
        .read_info()
        .context("Выберите скин в формате PNG")?;
    let info = png.info();
    ensure!(
        info.width == 64
            && (info.height == 64 || (info.height == 32 && model == Model::Classic))
            && info.animation_control.is_none(),
        "Ожидается PNG 64×64 (для Classic также 64×32)"
    );
    let mut pixels = vec![
        0;
        png.output_buffer_size()
            .context("Некорректный размер PNG")?
    ];
    png.next_frame(&mut pixels)
        .context("Повреждённый PNG скина")?;
    png.finish().context("Повреждённый PNG скина")?;
    Ok(())
}

pub fn import(lib: &Library, name: &str, model: Model, data: &[u8]) -> Result<SavedSkin> {
    let name = name.trim();
    ensure!(
        !name.is_empty() && name.chars().count() <= 100 && !name.chars().any(char::is_control),
        "Укажите название скина (до 100 символов)"
    );
    check_skin(data, model)?;
    let skin = SavedSkin {
        id: Uuid::new_v4(),
        name: name.to_owned(),
        model,
    };
    let path = lib.root().join("skins").join(format!("{}.png", skin.id));
    replace_file(&path, |f| Ok(f.write_all(data)?))?;
    if let Err(e) = lib.update(|s| {
        s.skins.push(skin.clone());
        Ok(())
    }) {
        let _ = fs::remove_file(path);
        return Err(e);
    }
    Ok(skin)
}

pub fn remove_skin(lib: &Library, id: Uuid) -> Result<Option<String>> {
    lib.update(|state| {
        let index = state
            .skins
            .iter()
            .position(|skin| skin.id == id)
            .context("Импортированный скин не найден")?;
        state.skins.remove(index);
        for account in &mut state.accounts {
            if account.skin == Some(id) {
                account.skin = None;
            }
        }
        Ok(())
    })?;
    // Commit the gallery and profile changes before removing their backing file.
    let path = lib.root().join("skins").join(format!("{id}.png"));
    match fs::remove_file(&path) {
        Ok(()) => Ok(None),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Ok(Some(format!(
            "Не удалось удалить файл {}: {error}",
            path.display()
        ))),
    }
}

pub fn skin_bytes(lib: &Library, id: Uuid) -> Result<Vec<u8>> {
    if let Some((_, _, _, bytes)) = STARTER_SKINS.iter().find(|s| s.0 == id) {
        return Ok(bytes.to_vec());
    }
    let data = bytes(
        fs::File::open(lib.root().join("skins").join(format!("{id}.png")))?,
        MAX_PNG,
    )?;
    Ok(data)
}

pub fn appearance(lib: &Library, id: Uuid) -> Result<MinecraftProfile> {
    Ok(online_session(lib, id)?.profile)
}

#[derive(Serialize)]
pub struct PublicSkin {
    url: String,
    variant: Option<String>,
}

pub fn public_skin(lib: &Library, id: Uuid) -> Result<Option<PublicSkin>> {
    let url = match lib.state()?.account(id)?.kind {
        AccountKind::Microsoft => format!(
            "https://sessionserver.mojang.com/session/minecraft/profile/{}",
            id.simple()
        ),
        AccountKind::Ely => format!(
            "{}/sessionserver/session/minecraft/profile/{}",
            crate::accounts::YGGDRASIL_ROOT,
            id.simple()
        ),
        AccountKind::Local => anyhow::bail!("У локального профиля нет сетевого скина"),
    };
    let response = success(client()?.get(url).timeout(Duration::from_secs(8)))?;
    if response.status() == reqwest::StatusCode::NO_CONTENT {
        return Ok(None);
    }
    let body = bytes(response, 128 * 1024)?;
    if body.is_empty() {
        return Ok(None);
    }
    let profile = serde_json::from_slice(&body)?;
    public_skin_from_profile(id, &profile)
}

fn public_skin_from_profile(id: Uuid, profile: &Value) -> Result<Option<PublicSkin>> {
    ensure!(
        profile["id"]
            .as_str()
            .and_then(|value| Uuid::parse_str(value).ok())
            == Some(id),
        "Mojang вернул другой профиль Minecraft"
    );
    let properties = profile["properties"]
        .as_array()
        .context("Mojang не вернул свойства профиля")?;
    let Some(textures) = properties
        .iter()
        .find(|property| property["name"] == "textures")
    else {
        return Ok(None);
    };
    let encoded = textures["value"]
        .as_str()
        .context("Некорректные текстуры профиля")?;
    let textures: Value = serde_json::from_slice(&STANDARD.decode(encoded)?)?;
    let textures = textures["textures"]
        .as_object()
        .context("Некорректные текстуры профиля")?;
    let Some(skin) = textures.get("SKIN") else {
        return Ok(None);
    };
    let url = skin["url"]
        .as_str()
        .context("Mojang не вернул адрес скина")?;
    Ok(Some(PublicSkin {
        url: texture_url(url)?.into(),
        variant: skin
            .pointer("/metadata/model")
            .and_then(Value::as_str)
            .map(str::to_owned),
    }))
}

fn is_hex_hash(value: &str) -> bool {
    (32..=64).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn texture_url(url: &str) -> Result<reqwest::Url> {
    let secure = if let Some(rest) = url.strip_prefix("http://textures.minecraft.net/") {
        format!("https://textures.minecraft.net/{rest}")
    } else if let Some(rest) = url.strip_prefix("http://ely.by/") {
        format!("https://ely.by/{rest}")
    } else {
        url.to_owned()
    };
    let url = allowed_url(&secure, &["textures.minecraft.net", "ely.by"])?;
    let valid = match url.host_str() {
        Some("textures.minecraft.net") => url
            .path()
            .strip_prefix("/texture/")
            .is_some_and(is_hex_hash),
        Some("ely.by") => url
            .path()
            .strip_prefix("/storage/skins/")
            .and_then(|name| name.strip_suffix(".png"))
            .is_some_and(is_hex_hash),
        _ => false,
    };
    ensure!(valid, "Неизвестная текстура Minecraft");
    Ok(url)
}

pub fn texture(url: &str) -> Result<Vec<u8>> {
    bytes(success(client()?.get(texture_url(url)?))?, MAX_PNG)
}

pub fn apply_skin(lib: &Library, account_id: Uuid, skin_id: Option<Uuid>) -> Result<()> {
    let state = lib.state()?;
    let account = state.account(account_id)?;
    ensure!(
        account.kind == AccountKind::Microsoft,
        "Гардероб доступен только для лицензионных аккаунтов Microsoft"
    );
    let session = online_session(lib, account_id)?;
    let request = if let Some(id) = skin_id {
        let skin = collection(&state)
            .find(|skin| skin.id == id)
            .context("Скин не найден")?;
        let data = skin_bytes(lib, skin.id)?;
        check_skin(&data, skin.model)?;
        let form = Form::new()
            .text(
                "variant",
                match skin.model {
                    Model::Classic => "classic",
                    Model::Slim => "slim",
                },
            )
            .part(
                "file",
                Part::bytes(data)
                    .file_name("skin.png")
                    .mime_str("image/png")?,
            );
        session
            .client
            .post(format!("{MINECRAFT}/minecraft/profile/skins"))
            .multipart(form)
    } else {
        session
            .client
            .delete(format!("{MINECRAFT}/minecraft/profile/skins/active"))
    };
    success(request.bearer_auth(session.credentials.access_token))
        .context("Minecraft не принял скин")?;
    lib.update(|s| {
        s.accounts
            .iter_mut()
            .find(|a| a.id == account_id)
            .context("Профиль удалён")?
            .skin = skin_id;
        Ok(())
    })
}

pub fn apply_cape(lib: &Library, account_id: Uuid, cape_id: Option<Uuid>) -> Result<()> {
    let session = online_session(lib, account_id)?;
    let url = format!("{MINECRAFT}/minecraft/profile/capes/active");
    let request = if let Some(id) = cape_id {
        ensure!(
            session.profile.capes.iter().any(|c| c.id == id),
            "Этот плащ не принадлежит аккаунту"
        );
        session
            .client
            .put(url)
            .json(&serde_json::json!({"capeId": id}))
    } else {
        session.client.delete(url)
    };
    success(request.bearer_auth(session.credentials.access_token))
        .context("Не удалось сменить плащ")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn public_preview_uses_only_the_matching_profiles_mojang_texture() -> Result<()> {
        let id = Uuid::new_v4();
        let profile = |textures: Value| {
            json!({
                "id": id.simple().to_string(),
                "properties": [{ "name": "textures", "value": STANDARD.encode(textures.to_string()) }],
            })
        };
        let hash = "a".repeat(64);
        let data = profile(json!({"textures":{"SKIN":{
            "url": format!("http://textures.minecraft.net/texture/{hash}"),
            "metadata": {"model":"slim"}
        }}}));
        let skin = public_skin_from_profile(id, &data)?.unwrap();
        assert_eq!(
            skin.url,
            format!("https://textures.minecraft.net/texture/{hash}")
        );
        assert_eq!(skin.variant.as_deref(), Some("slim"));
        assert!(public_skin_from_profile(id, &profile(json!({"textures":{}})))?.is_none());
        assert!(public_skin_from_profile(Uuid::nil(), &data).is_err());
        let ely_hash = "69c6740d2993e5d6f6a7fc92420efc29";
        let ely_data = profile(json!({"textures":{"SKIN":{
            "url": format!("http://ely.by/storage/skins/{ely_hash}.png")
        }}}));
        let ely_skin = public_skin_from_profile(id, &ely_data)?.unwrap();
        assert_eq!(
            ely_skin.url,
            format!("https://ely.by/storage/skins/{ely_hash}.png")
        );
        assert!(ely_skin.variant.is_none());
        let external = profile(json!({"textures":{"SKIN":{"url":"https://example.org/skin"}}}));
        assert!(public_skin_from_profile(id, &external).is_err());
        Ok(())
    }
}
