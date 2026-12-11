use super::{Reply, worker};
use anyhow::Context;
use gmfn_launcher::accounts::{self, LoginMethod, MinecraftProfile};
use gmfn_launcher::content::cards::{self, InstalledContent, ProjectCard};
use gmfn_launcher::content::packs::{self, BrowseQuery};
use gmfn_launcher::content::{self, CurseVersions, DraftItem, Project, Source};
use gmfn_launcher::library::{Library, LibraryState};
use gmfn_launcher::mods::{self, ContentKind, ModFile};
use gmfn_launcher::wardrobe::{self, Model, SavedSkin, Wardrobe};
use std::collections::HashMap;
use std::process::Command;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use tauri::ipc::{Channel, Response};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};
use uuid::Uuid;

#[tauri::command]
pub async fn content_search(
    id: Uuid,
    source: Source,
    kind: ContentKind,
    query: String,
    offset: u32,
) -> Reply<Vec<Project>> {
    worker(move |lib| content::search(lib, id, source, kind, &query, offset)).await
}
#[tauri::command]
pub async fn browse_curseforge(id: Uuid, options: BrowseQuery) -> Reply<Response> {
    worker(move |lib| {
        Ok(Response::new(
            packs::browse_curseforge(lib, id, options)?.to_string(),
        ))
    })
    .await
}
#[tauri::command]
pub async fn curse_pack_versions(
    id: Uuid,
    project: u64,
    offset: u32,
    game_version: Option<String>,
) -> Reply<Response> {
    worker(move |lib| {
        Ok(Response::new(
            packs::curse_pack_versions(lib, id, project, offset, game_version.as_deref())?
                .to_string(),
        ))
    })
    .await
}
#[tauri::command]
pub async fn curse_categories(id: Uuid, kind: Option<ContentKind>) -> Reply<Response> {
    worker(move |lib| {
        Ok(Response::new(
            packs::curse_categories(lib, id, kind)?.to_string(),
        ))
    })
    .await
}
#[tauri::command]
pub async fn install_catalog_pack(
    app: AppHandle,
    id: Uuid,
    source: Source,
    project: String,
    version: String,
) -> Reply<LibraryState> {
    super::finish_before_exit(
        app,
        worker(move |lib| {
            packs::install(lib, id, source, &project, &version)?;
            lib.state()
        }),
    )
    .await
}
#[tauri::command]
pub fn open_project(url: String) -> Reply<()> {
    let parsed = tauri::Url::parse(&url).map_err(|e| e.to_string())?;
    if parsed.scheme() != "https"
        || !matches!(
            parsed.host_str(),
            Some("modrinth.com" | "www.curseforge.com")
        )
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.port().is_some()
    {
        return Err("Неизвестный адрес каталога".into());
    }
    open_browser(parsed.as_str()).map_err(|e| e.to_string())
}
#[tauri::command]
pub async fn curseforge_versions(
    id: Uuid,
    kind: ContentKind,
    project: String,
    offset: Option<u32>,
) -> Reply<CurseVersions> {
    worker(move |lib| content::curseforge_file_choices(lib, id, kind, &project, offset)).await
}
#[tauri::command]
pub async fn content_install(
    app: AppHandle,
    id: Uuid,
    source: Source,
    kind: ContentKind,
    project: String,
    version: Option<String>,
) -> Reply<Vec<String>> {
    super::finish_before_exit(
        app,
        worker(move |lib| {
            content::install_with_version(lib, id, source, kind, &project, version.as_deref())
        }),
    )
    .await
}
#[tauri::command]
pub async fn content_files(id: Uuid, kind: ContentKind) -> Reply<Vec<InstalledContent>> {
    worker(move |lib| cards::list(lib, id, kind)).await
}
#[tauri::command]
pub async fn content_project_cards(
    id: Uuid,
    source: Source,
    projects: Vec<String>,
) -> Reply<HashMap<String, ProjectCard>> {
    worker(move |lib| cards::projects(lib, id, source, &projects)).await
}
#[tauri::command]
pub async fn content_install_draft(
    app: AppHandle,
    id: Uuid,
    items: Vec<DraftItem>,
) -> Reply<Vec<String>> {
    super::finish_before_exit(
        app,
        worker(move |lib| content::install_draft(lib, id, &items)),
    )
    .await
}
#[tauri::command]
pub async fn content_toggle(
    id: Uuid,
    kind: ContentKind,
    file_name: String,
    enabled: bool,
) -> Reply<ModFile> {
    worker(move |lib| mods::toggle_file(lib, id, kind, &file_name, enabled)).await
}
#[tauri::command]
pub async fn content_remove(id: Uuid, kind: ContentKind, file_name: String) -> Reply<()> {
    worker(move |lib| mods::remove_file(lib, id, kind, &file_name)).await
}
#[tauri::command]
pub async fn select_account(id: Uuid) -> Reply<LibraryState> {
    worker(move |lib| {
        lib.select_account(id)?;
        lib.state()
    })
    .await
}
#[tauri::command]
pub async fn remove_account(id: Uuid) -> Reply<LibraryState> {
    worker(move |lib| {
        lib.remove_account(id)?;
        lib.state()
    })
    .await
}

pub type Login = Mutex<Option<Arc<AtomicBool>>>;

fn open_browser(url: &str) -> anyhow::Result<()> {
    let mut browser = if cfg!(windows) {
        let mut cmd = Command::new("rundll32.exe");
        cmd.arg("url.dll,FileProtocolHandler");
        cmd
    } else {
        Command::new(if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        })
    };
    browser
        .arg(url)
        .spawn()
        .context("Не удалось открыть системный браузер")?;
    Ok(())
}

#[tauri::command]
pub async fn open_curseforge(kind: ContentKind) -> Reply<()> {
    let url = match kind {
        ContentKind::Mod => "https://www.curseforge.com/minecraft/mc-mods",
        ContentKind::Shader => "https://www.curseforge.com/minecraft/shaders",
        ContentKind::Resourcepack => "https://www.curseforge.com/minecraft/texture-packs",
    };
    open_browser(url).map_err(|e| e.to_string())
}

// Each window keeps the account it was opened for, even if the launch profile changes.
#[tauri::command]
pub async fn open_wardrobe(app: AppHandle, id: Option<Uuid>) -> Reply<()> {
    let label = format!(
        "wardrobe-{}",
        id.map_or_else(|| "preview".into(), |v| v.to_string())
    );
    if let Some(window) = app.get_webview_window(&label) {
        return window
            .unminimize()
            .and_then(|_| window.set_focus())
            .map_err(|e| e.to_string());
    }
    let main = app
        .get_webview_window("main")
        .ok_or("Окно лаунчера закрыто")?;
    WebviewWindowBuilder::new(&app, label, WebviewUrl::App("wardrobe.html".into()))
        .title("Гардероб — GMFN Launcher")
        .inner_size(860.0, 680.0)
        .min_inner_size(380.0, 420.0)
        .parent(&main)
        .and_then(|builder| builder.build())
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn wardrobe_state(id: Option<Uuid>) -> Reply<Wardrobe> {
    worker(move |lib| wardrobe::wardrobe(lib, id)).await
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DevicePrompt {
    verification_uri: String,
    user_code: String,
}

#[tauri::command]
pub fn open_microsoft_verification(uri: String) -> Reply<()> {
    let url = accounts::device_verification_url(&uri).map_err(|e| e.to_string())?;
    open_browser(url.as_str()).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn microsoft_login(
    login: tauri::State<'_, Login>,
    method: LoginMethod,
    code: Channel<DevicePrompt>,
) -> Reply<LibraryState> {
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut active = login.lock().unwrap();
        if active.is_some() {
            return Err("Вход уже выполняется".into());
        }
        *active = Some(cancel.clone());
    }
    let result = worker(move |lib| {
        accounts::microsoft_sign_in(
            lib,
            method,
            open_browser,
            |uri, short_code| {
                code.send(DevicePrompt {
                    verification_uri: uri.to_owned(),
                    user_code: short_code.to_owned(),
                })
                .context("Окно входа закрыто")
            },
            || cancel.load(Ordering::Relaxed),
        )?;
        lib.state()
    })
    .await;
    *login.lock().unwrap() = None;
    result
}
#[tauri::command]
pub fn cancel_microsoft_login(login: tauri::State<'_, Login>) {
    if let Some(cancel) = login.lock().unwrap().as_ref() {
        cancel.store(true, Ordering::Relaxed);
    }
}
#[tauri::command]
pub async fn minecraft_appearance(id: Uuid) -> Reply<MinecraftProfile> {
    worker(move |lib| wardrobe::appearance(lib, id)).await
}
#[tauri::command]
pub async fn minecraft_texture(url: String) -> Reply<Response> {
    worker(move |_| Ok(Response::new(wardrobe::texture(&url)?))).await
}
#[tauri::command]
pub async fn skin_bytes(id: Uuid) -> Reply<Response> {
    worker(move |lib| Ok(Response::new(wardrobe::skin_bytes(lib, id)?))).await
}
#[tauri::command]
pub async fn import_skin(name: String, model: Model, data: Vec<u8>) -> Reply<SavedSkin> {
    worker(move |lib| wardrobe::import(lib, &name, model, &data)).await
}

#[tauri::command]
pub async fn remove_skin(id: Uuid) -> Reply<Option<String>> {
    worker(move |lib| wardrobe::remove_skin(lib, id)).await
}

#[tauri::command]
pub async fn apply_skin(id: Uuid, skin_id: Option<Uuid>) -> Reply<LibraryState> {
    worker(move |lib: &Library| {
        wardrobe::apply_skin(lib, id, skin_id)?;
        lib.state()
    })
    .await
}
#[tauri::command]
pub async fn apply_cape(id: Uuid, cape_id: Option<Uuid>) -> Reply<()> {
    worker(move |lib| wardrobe::apply_cape(lib, id, cape_id)).await
}
