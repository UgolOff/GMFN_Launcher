#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod discord;
mod features;
mod sharing;
#[cfg(all(windows, target_arch = "x86_64"))]
mod update_window;

use anyhow::{Context, Result, ensure};
use gmfn_launcher::catalog::{Mojang, VersionFilters};
use gmfn_launcher::launch::{LaunchProgress, launch_with_session};
use gmfn_launcher::library::{Library, LibraryState, NameConflict};
use gmfn_launcher::mods::{self, ModFile};
use serde::Serialize;
use std::collections::{HashMap, hash_map::Entry};
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use tauri::ipc::{Channel, InvokeBody, Request, Response};
use tauri::{AppHandle, Manager, RunEvent};
use uuid::Uuid;

type Reply<T> = Result<T, String>;

async fn worker<T: Send + 'static>(
    job: impl FnOnce(&Library) -> Result<T> + Send + 'static,
) -> Reply<T> {
    blocking(move || job(&Library::open_configured()?)).await
}

async fn blocking<T: Send + 'static>(job: impl FnOnce() -> Result<T> + Send + 'static) -> Reply<T> {
    tauri::async_runtime::spawn_blocking(job)
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
async fn data_directory() -> Reply<PathBuf> {
    blocking(Library::configured_directory).await
}

#[tauri::command]
async fn pick_data_directory(window: tauri::WebviewWindow) -> Reply<Option<PathBuf>> {
    blocking(move || {
        Ok(rfd::FileDialog::new()
            .set_parent(&window)
            .set_title("Папка данных GMFN Launcher")
            .pick_folder())
    })
    .await
}

#[tauri::command]
async fn change_data_directory(app: AppHandle, path: PathBuf) -> Reply<()> {
    let handle = app.clone();
    finish_before_exit(
        app,
        blocking(move || {
            Library::change_data_directory(&path)?;
            let _ = handle
                .state::<discord::Presence>()
                .sync_settings(Library::state);
            Ok(())
        }),
    )
    .await
}

#[tauri::command]
async fn library_state(app: AppHandle) -> Reply<LibraryState> {
    blocking(move || {
        app.state::<discord::Presence>()
            .sync_settings(Library::state)
    })
    .await
}

#[tauri::command]
async fn select_instance(id: Uuid) -> Reply<LibraryState> {
    worker(move |lib| {
        lib.select(id)?;
        lib.state()
    })
    .await
}

#[derive(Serialize)]
#[serde(untagged)]
enum NameChange {
    Saved(Box<LibraryState>),
    Conflict { suggestion: String },
}

fn name_change<T>(lib: &Library, result: Result<T>) -> Result<NameChange> {
    match result {
        Ok(_) => Ok(NameChange::Saved(Box::new(lib.state()?))),
        Err(e) => match e.downcast::<NameConflict>() {
            Ok(conflict) => Ok(NameChange::Conflict {
                suggestion: conflict.suggestion,
            }),
            Err(e) => Err(e),
        },
    }
}

#[tauri::command]
async fn rename_instance(id: Uuid, name: String) -> Reply<NameChange> {
    worker(move |lib| name_change(lib, lib.rename(id, &name))).await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RemovedInstance {
    state: LibraryState,
    cleanup_warning: Option<String>,
}

#[tauri::command]
async fn remove_instance(id: Uuid) -> Reply<RemovedInstance> {
    worker(move |lib| {
        let cleanup_warning = lib.remove_instance(id)?;
        Ok(RemovedInstance {
            state: lib.state()?,
            cleanup_warning,
        })
    })
    .await
}

#[tauri::command]
async fn set_instance_memory(id: Uuid, memory_mib: Option<NonZeroU32>) -> Reply<LibraryState> {
    worker(move |lib| {
        lib.set_memory(id, memory_mib)?;
        lib.state()
    })
    .await
}

#[tauri::command]
async fn instance_mods(id: Uuid) -> Reply<Vec<ModFile>> {
    worker(move |lib| mods::list(lib, id)).await
}

#[tauri::command]
async fn set_instance_mod_enabled(id: Uuid, file_name: String, enabled: bool) -> Reply<ModFile> {
    worker(move |lib| mods::set_enabled(lib, id, &file_name, enabled)).await
}

#[tauri::command]
async fn open_game_dir(id: Uuid) -> Reply<()> {
    worker(move |lib| {
        let path = lib.game_dir(id)?;
        ensure!(
            path.is_dir(),
            "Игровая папка не найдена: {}",
            path.display()
        );
        let opener = if cfg!(windows) {
            "explorer.exe"
        } else if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        let status = Command::new(opener)
            .arg(path)
            .status()
            .context("Не удалось открыть игровую папку")?;
        // Explorer can return a nonzero status after handing off to the shell.
        ensure!(
            cfg!(windows) || status.success(),
            "Не удалось открыть игровую папку: {status}"
        );
        Ok(())
    })
    .await
}

#[derive(Serialize)]
struct Version {
    id: String,
    kind: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Catalog {
    versions: Vec<Version>,
    refresh_error: Option<String>,
    refresh_due: bool,
}

#[tauri::command]
async fn catalog(cached: Option<bool>) -> Reply<Option<Catalog>> {
    worker(move |lib| {
        let mojang = Mojang::new(lib.root())?;
        let (catalog, refresh_error, refresh_due) = if cached == Some(true) {
            let Ok(catalog) = mojang.cached_catalog() else {
                return Ok(None);
            };
            (catalog, None, !mojang.catalog_is_fresh())
        } else {
            let snapshot = mojang.catalog()?;
            (snapshot.catalog, snapshot.refresh_error, false)
        };
        let filters = lib.state()?.settings.filters;
        let versions = catalog
            .visible(&filters)
            .map(|v| Version {
                id: v.id.clone(),
                kind: v.kind.clone(),
            })
            .collect();
        Ok(Some(Catalog {
            versions,
            refresh_error,
            refresh_due,
        }))
    })
    .await
}

#[tauri::command]
async fn add_instance(
    version_id: String,
    name: Option<String>,
    loader: Option<gmfn_launcher::loaders::LoaderKind>,
) -> Reply<NameChange> {
    worker(move |lib| {
        let entry = Mojang::new(lib.root())?.entry(&version_id)?;
        let loader = loader
            .map(|kind| gmfn_launcher::loaders::resolve(kind, &entry.id))
            .transpose()?;
        name_change(lib, lib.add_with_loader(&entry, name.as_deref(), loader))
    })
    .await
}

#[tauri::command]
async fn set_filters(filters: VersionFilters) -> Reply<LibraryState> {
    worker(move |lib| {
        lib.update_settings(|s| s.filters = filters)?;
        lib.state()
    })
    .await
}

#[tauri::command]
async fn set_settings(
    app: AppHandle,
    filters: VersionFilters,
    default_memory_mib: NonZeroU32,
    sync_game_options: bool,
    fullscreen: Option<bool>,
    discord_rpc: Option<bool>,
) -> Reply<LibraryState> {
    blocking(move || {
        app.state::<discord::Presence>().sync_settings(|lib| {
            lib.update_settings(|s| {
                s.filters = filters;
                s.default_memory_mib = default_memory_mib;
                s.sync_game_options = sync_game_options;
                s.fullscreen = fullscreen;
                if let Some(enabled) = discord_rpc {
                    s.discord_rpc = enabled;
                }
            })?;
            lib.state()
        })
    })
    .await
}

#[tauri::command]
async fn set_nickname(nickname: String) -> Reply<LibraryState> {
    worker(move |lib| {
        lib.set_local_nickname(Some(&nickname))?;
        lib.state()
    })
    .await
}

#[tauri::command]
async fn instance_banner(id: Uuid) -> Reply<Response> {
    worker(move |lib| {
        let bytes = match lib.banner(id)? {
            Some(banner) => std::fs::read(banner.path)?,
            None => Vec::new(),
        };
        Ok(Response::new(bytes))
    })
    .await
}

#[tauri::command]
async fn set_instance_banner(request: Request<'_>) -> Reply<()> {
    let id = request
        .headers()
        .get("gmfn-instance-id")
        .and_then(|header| header.to_str().ok())
        .and_then(|id| Uuid::parse_str(id).ok())
        .ok_or_else(|| "Некорректный ID сборки".to_owned())?;
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err("Не удалось прочитать изображение шапки".into());
    };
    let bytes = bytes.clone();
    worker(move |lib| lib.set_banner_bytes(id, &bytes)).await
}

#[tauri::command]
async fn reset_instance_banner(id: Uuid) -> Reply<()> {
    worker(move |lib| lib.set_banner(id, None)).await
}

#[derive(Default)]
struct ActiveOperations {
    active: usize,
    exit_code: Option<i32>,
    games: HashMap<Uuid, Arc<AtomicBool>>,
}

async fn finish_before_exit<T>(
    app: AppHandle,
    operation: impl Future<Output = Reply<T>>,
) -> Reply<T> {
    let sessions = app.state::<Mutex<ActiveOperations>>();
    {
        let mut sessions = sessions.lock().unwrap();
        if sessions.exit_code.is_some() {
            return Err("Лаунчер закрывается".into());
        }
        sessions.active += 1;
    }
    let result = operation.await;
    let mut sessions = sessions.lock().unwrap();
    sessions.active -= 1;
    if sessions.active == 0
        && let Some(code) = sessions.exit_code
    {
        drop(sessions);
        app.exit(code);
    }
    result
}

#[tauri::command]
async fn launch_instance(app: AppHandle, id: Uuid, progress: Channel<LaunchProgress>) -> Reply<()> {
    let sessions = app.state::<Mutex<ActiveOperations>>();
    let stop = Arc::new(AtomicBool::new(false));
    if let Entry::Vacant(slot) = sessions.lock().unwrap().games.entry(id) {
        slot.insert(stop.clone());
    } else {
        return Err("Сборка уже запускается".into());
    }
    let handle = app.clone();
    let result = finish_before_exit(
        app.clone(),
        worker(move |lib| {
            launch_with_session(
                lib,
                id,
                |event| {
                    let _ = progress.send(event);
                },
                Some(&stop),
                |game| handle.state::<discord::Presence>().playing(game),
            )
        }),
    )
    .await;
    sessions.lock().unwrap().games.remove(&id);
    result
}

#[tauri::command]
fn stop_instance(app: AppHandle, id: Uuid) -> Reply<()> {
    let sessions = app.state::<Mutex<ActiveOperations>>();
    if let Some(stop) = sessions.lock().unwrap().games.get(&id) {
        stop.store(true, Ordering::Relaxed);
    }
    Ok(())
}

fn main() {
    #[cfg(all(windows, target_arch = "x86_64"))]
    let installation = match update_window::open_installation() {
        Ok(installation) => installation,
        Err(error) => {
            gmfn_updater::show_error(&format!("Не удалось открыть GMFN Launcher: {error:#}"));
            return;
        }
    };
    #[cfg(windows)]
    if let Err(error) = sharing::register_protocol() {
        eprintln!("Не удалось зарегистрировать ссылки gmfn: {error}");
    }
    let builder = tauri::Builder::default();
    #[cfg(all(windows, target_arch = "x86_64"))]
    let builder = builder.manage(installation);
    builder
        .manage(Mutex::new(ActiveOperations::default()))
        .manage(features::Login::default())
        .manage(discord::Presence::start())
        .setup(|app| {
            #[cfg(all(windows, target_arch = "x86_64"))]
            match update_window::show(app) {
                Ok(true) => return Ok(()),
                Ok(false) => {}
                Err(error) => eprintln!("Не удалось открыть окно обновления: {error:#}"),
            }
            app.get_webview_window("main")
                .expect("Главное окно не найдено")
                .show()?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            #[cfg(all(windows, target_arch = "x86_64"))]
            update_window::check_launcher_update,
            #[cfg(all(windows, target_arch = "x86_64"))]
            update_window::install_launcher_update,
            #[cfg(all(windows, target_arch = "x86_64"))]
            update_window::open_launcher,
            library_state,
            data_directory,
            pick_data_directory,
            change_data_directory,
            select_instance,
            rename_instance,
            remove_instance,
            set_instance_memory,
            instance_mods,
            set_instance_mod_enabled,
            open_game_dir,
            sharing::share_instance,
            sharing::preview_pack,
            sharing::import_pack,
            sharing::pick_pack_files,
            sharing::review_mods,
            sharing::trust_mod,
            sharing::startup_pack_link,
            catalog,
            add_instance,
            set_filters,
            set_settings,
            set_nickname,
            instance_banner,
            set_instance_banner,
            reset_instance_banner,
            features::content_search,
            features::browse_curseforge,
            features::curse_pack_versions,
            features::curse_categories,
            features::install_catalog_pack,
            features::open_project,
            features::curseforge_versions,
            features::content_install,
            features::content_install_draft,
            features::content_files,
            features::content_project_cards,
            features::content_toggle,
            features::content_remove,
            features::select_account,
            features::remove_account,
            features::microsoft_login,
            features::open_microsoft_verification,
            features::cancel_microsoft_login,
            features::open_curseforge,
            features::open_wardrobe,
            features::wardrobe_state,
            features::minecraft_appearance,
            features::minecraft_texture,
            features::skin_bytes,
            features::import_skin,
            features::remove_skin,
            features::apply_skin,
            features::apply_cape,
            stop_instance,
            launch_instance
        ])
        .build(tauri::generate_context!())
        .expect("Не удалось открыть окно GMFN Launcher")
        .run(|app, event| {
            if let RunEvent::ExitRequested { api, code, .. } = event {
                let sessions = app.state::<Mutex<ActiveOperations>>();
                let mut sessions = sessions.lock().unwrap();
                sessions.exit_code = Some(code.unwrap_or(0));
                // Let a running game save its options, or a directory copy finish publishing.
                if sessions.active != 0 {
                    api.prevent_exit();
                }
            }
        });
}
