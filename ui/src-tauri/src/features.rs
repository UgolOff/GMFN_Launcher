use super::{Reply, worker};
use anyhow::Context;
use gmfn_launcher::accounts::{self, LoginMethod, MinecraftProfile};
use gmfn_launcher::content::cards::{self, InstalledContent, ProjectCard};
use gmfn_launcher::content::packs::{self, BrowseQuery};
use gmfn_launcher::content::updates;
use gmfn_launcher::content::{self, CurseVersions, DraftItem, Project, Source};
use gmfn_launcher::launch::LaunchProgress;
use gmfn_launcher::library::{Library, LibraryState};
use gmfn_launcher::loaders::{self, LoaderKind};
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
pub async fn loader_game_versions(loader: LoaderKind) -> Reply<Vec<String>> {
    super::blocking(move || loaders::supported_games(loader)).await
}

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
pub async fn curse_project_page(id: Uuid, project: u64) -> Reply<packs::CurseProjectPage> {
    worker(move |lib| packs::curse_project_page(lib, id, project)).await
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
) -> Reply<content::InstallReport> {
    super::finish_before_exit(
        app,
        worker(move |lib| {
            content::install_with_version(lib, id, source, kind, &project, version.as_deref())
        }),
    )
    .await
}
#[tauri::command]
pub async fn content_updates(
    id: Uuid,
    before_launch: Option<bool>,
    progress: Channel<LaunchProgress>,
) -> Reply<updates::Report> {
    worker(move |lib| {
        updates::check_with_progress(lib, id, before_launch.unwrap_or_default(), |event| {
            let _ = progress.send(event);
        })
    })
    .await
}
#[tauri::command]
pub async fn mod_history(id: Uuid, file_name: String) -> Reply<updates::History> {
    worker(move |lib| updates::history(lib, id, &file_name)).await
}
#[tauri::command]
pub async fn apply_content_versions(
    app: AppHandle,
    id: Uuid,
    items: Vec<updates::Selection>,
    progress: Channel<LaunchProgress>,
) -> Reply<()> {
    super::finish_before_exit(
        app,
        worker(move |lib| {
            updates::apply_with_progress(lib, id, items, |event| {
                let _ = progress.send(event);
            })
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
    progress: Channel<LaunchProgress>,
) -> Reply<content::InstallReport> {
    super::finish_before_exit(
        app,
        worker(move |lib| {
            content::install_draft_with_progress(lib, id, &items, |event| {
                let _ = progress.send(event);
            })
        }),
    )
    .await
}
#[tauri::command]
pub async fn set_mod_update_excluded(id: Uuid, file_name: String, excluded: bool) -> Reply<()> {
    worker(move |lib| updates::set_mod_update_excluded(lib, id, &file_name, excluded)).await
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
pub async fn remove_account(app: AppHandle, id: Uuid) -> Reply<LibraryState> {
    let state = worker(move |lib| {
        lib.remove_account(id)?;
        lib.state()
    })
    .await?;
    if let Some(window) = app.get_webview_window(&format!("wardrobe-{id}")) {
        let _ = window.close();
    }
    Ok(state)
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

// Each window keeps the Microsoft account it was opened for, even if the launch profile changes.
#[tauri::command]
pub async fn open_wardrobe(app: AppHandle, id: Option<Uuid>) -> Reply<()> {
    let id = id.ok_or("Гардероб доступен только после входа через Microsoft")?;
    worker(move |lib| {
        anyhow::ensure!(
            lib.state()?.account(id)?.kind == accounts::AccountKind::Microsoft,
            "Гардероб доступен только для лицензионных аккаунтов Microsoft"
        );
        Ok(())
    })
    .await?;
    let label = format!("wardrobe-{id}");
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

#[derive(serde::Serialize)]
#[serde(untagged)]
pub enum ElyLoginReply {
    TwoFactor {
        #[serde(rename = "twoFactorRequired")]
        two_factor_required: bool,
    },
    Saved(LibraryState),
}

#[tauri::command]
pub async fn ely_login(
    login: String,
    password: String,
    totp: Option<String>,
) -> Reply<ElyLoginReply> {
    worker(
        move |lib| match accounts::ely_sign_in(lib, &login, &password, totp.as_deref()) {
            Ok(()) => Ok(ElyLoginReply::Saved(lib.state()?)),
            Err(error) if error.is::<accounts::TwoFactorRequired>() => {
                Ok(ElyLoginReply::TwoFactor {
                    two_factor_required: true,
                })
            }
            Err(error) => Err(error),
        },
    )
    .await
}

#[tauri::command]
pub fn open_ely_skins() -> Reply<()> {
    open_browser("https://ely.by/skins").map_err(|e| e.to_string())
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
pub async fn minecraft_skin(id: Uuid) -> Reply<Option<wardrobe::PublicSkin>> {
    worker(move |lib| wardrobe::public_skin(lib, id)).await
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
