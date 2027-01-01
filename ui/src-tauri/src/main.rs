#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod discord;
mod features;
mod sharing;
#[cfg(all(windows, target_arch = "x86_64"))]
mod update_window;

use anyhow::{Context, Result, ensure};
use gmfn_launcher::catalog::{Mojang, VersionFilters};
use gmfn_launcher::content::migration::{Migration, migrate};
use gmfn_launcher::content::prism;
use gmfn_launcher::content::updates;
use gmfn_launcher::launch::{LaunchProgress, ModFailure, launch_with_session};
use gmfn_launcher::library::{
    BannerKind, InstanceSort, Library, LibraryState, NameConflict, RenamePolicy,
};
use gmfn_launcher::loaders::LoaderKind;
use gmfn_launcher::mods::{self, ModFile};
use serde::{Deserialize, Serialize};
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

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    name: Option<String>,
    body: Option<String>,
    html_url: String,
}

#[derive(Serialize)]
struct ReleaseNotes {
    version: String,
    name: String,
    body: String,
    url: String,
}

#[tauri::command]
async fn bedrock_banner() -> Reply<Response> {
    use std::io::Read;
    worker(|_| {
        let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").context("LOCALAPPDATA")?);
        let path = local.join(r"Packages\Microsoft.4297127D64EC6_8wekyb3d8bbwe\LocalCache\Local\game\media\background.zip");
        let mut archive = zip::ZipArchive::new(std::fs::File::open(path)?)?;
        let name = archive.file_names().find(|name| {
            let stem = name.split('.').next().unwrap_or_default().to_ascii_lowercase();
            (stem.ends_with("_hero") && !stem.starts_with("realms") && !stem.starts_with("dungeons")
                && !stem.starts_with("legends") || stem == "bedrock")
                && name.ends_with(".png")
        }).context("Minecraft hero")?.to_owned();
        let image = archive.by_name(&name)?;
        ensure!(image.size() <= 24 * 1024 * 1024, "Banner too large");
        let mut bytes = Vec::new();
        image.take(24 * 1024 * 1024).read_to_end(&mut bytes)?;
        Ok(Response::new(bytes))
    }).await
}

#[tauri::command]
fn launch_bedrock(preview: bool) -> Reply<()> {
    #[cfg(windows)]
    {
        use std::ptr::null;
        use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};

        let game = if preview {
            windows_sys::w!(r"shell:AppsFolder\Microsoft.MinecraftWindowsBeta_8wekyb3d8bbwe!Game")
        } else {
            windows_sys::w!(r"shell:AppsFolder\Microsoft.MinecraftUWP_8wekyb3d8bbwe!Game")
        };
        // SAFETY: game is a static NUL-terminated string. All optional arguments are null.
        let result = unsafe {
            ShellExecuteW(std::ptr::null_mut(), null(), game, null(), null(), SW_SHOWNORMAL)
        };
        if result as isize <= 32 {
            return Err(format!(
                "Не удалось открыть {} (код {}). Проверьте установку в Microsoft Store.",
                if preview { "Minecraft Preview" } else { "Minecraft for Windows" },
                result as isize
            ));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    Err("Запуск Bedrock доступен только в Windows.".into())
}

#[tauri::command]
fn launcher_version() -> &'static str {
    env!("GMFN_RELEASE_VERSION")
}

#[tauri::command]
async fn release_notes() -> Reply<Vec<ReleaseNotes>> {
    blocking(|| {
        let releases = reqwest::blocking::Client::builder()
            .user_agent("GMFN Launcher")
            .connect_timeout(std::time::Duration::from_secs(8))
            .timeout(std::time::Duration::from_secs(15))
            .build()?
            .get("https://api.github.com/repos/UgolOff/GMFN_Launcher/releases?per_page=100")
            .send()?
            .error_for_status()?
            .json::<Vec<GithubRelease>>()?;
        Ok(releases
            .into_iter()
            .map(|release| ReleaseNotes {
                version: release.tag_name.trim_start_matches('v').to_owned(),
                name: release.name.unwrap_or_default(),
                body: release.body.unwrap_or_default(),
                url: release.html_url,
            })
            .collect())
    })
    .await
}

#[tauri::command]
fn open_release_page(url: String) -> Reply<()> {
    let parsed = tauri::Url::parse(&url).map_err(|e| e.to_string())?;
    if parsed.scheme() != "https"
        || parsed.host_str() != Some("github.com")
        || !parsed.path().starts_with("/UgolOff/GMFN_Launcher/")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.port().is_some()
    {
        return Err("Неизвестный адрес релиза".into());
    }
    let mut command = if cfg!(windows) {
        let mut command = Command::new("rundll32.exe");
        command.arg("url.dll,FileProtocolHandler");
        command
    } else {
        Command::new(if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        })
    };
    command
        .arg(parsed.as_str())
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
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
async fn rename_instance(id: Uuid, name: String, rename_folder: Option<bool>) -> Reply<NameChange> {
    worker(move |lib| {
        name_change(
            lib,
            lib.rename_with_folder(id, &name, rename_folder.unwrap_or(false)),
        )
    })
    .await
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
async fn set_mod_update_check(id: Uuid, enabled: bool) -> Reply<LibraryState> {
    worker(move |lib| {
        lib.set_mod_update_check(id, enabled)?;
        lib.state()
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
async fn set_instance_pinned(id: Uuid, pinned: bool) -> Reply<LibraryState> {
    worker(move |lib| {
        lib.set_pinned(id, pinned)?;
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
        let versions = catalog
            .versions
            .into_iter()
            .map(|v| Version {
                id: v.id,
                kind: v.kind,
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
    loader: Option<LoaderKind>,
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
async fn import_prism_instance(
    app: AppHandle,
    window: tauri::WebviewWindow,
    archive: bool,
    progress: Channel<prism::ImportProgress>,
) -> Reply<Option<LibraryState>> {
    let path = blocking(move || {
        let dialog = rfd::FileDialog::new().set_parent(&window);
        Ok(if archive {
            dialog
                .set_title("Выберите ZIP-архив сборки Prism Launcher")
                .add_filter("ZIP", &["zip"])
                .pick_file()
        } else {
            let dialog = dialog.set_title("Выберите папку сборки Prism Launcher");
            match prism::instances_dir() {
                Some(path) => dialog.set_directory(path).pick_folder(),
                None => dialog.pick_folder(),
            }
        })
    })
    .await?;
    let Some(path) = path else { return Ok(None) };
    let sessions = app.state::<Mutex<ActiveOperations>>();
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut guard = sessions.lock().unwrap();
        if guard.prism_import.is_some() {
            return Err("Импорт из Prism Launcher уже выполняется".into());
        }
        guard.prism_import = Some(cancel.clone());
    }
    let result = finish_before_exit(
        app.clone(),
        worker(move |lib| {
            prism::import_with_progress(
                lib,
                &path,
                |event| {
                    let _ = progress.send(event);
                },
                Some(&cancel),
            )?;
            Ok(Some(lib.state()?))
        }),
    )
    .await;
    sessions.lock().unwrap().prism_import = None;
    result
}

#[tauri::command]
fn cancel_prism_import(app: AppHandle) -> Reply<()> {
    let sessions = app.state::<Mutex<ActiveOperations>>();
    if let Some(cancel) = &sessions.lock().unwrap().prism_import {
        cancel.store(true, Ordering::Relaxed);
    }
    Ok(())
}

#[derive(Serialize)]
struct MigratedInstance {
    state: LibraryState,
    #[serde(flatten)]
    migration: Migration,
}

#[tauri::command]
async fn migrate_instance(
    app: AppHandle,
    id: Uuid,
    version_id: String,
    loader: Option<LoaderKind>,
    name: Option<String>,
    progress: Channel<LaunchProgress>,
) -> Reply<MigratedInstance> {
    finish_before_exit(
        app,
        worker(move |lib| {
            let migration = migrate(lib, id, &version_id, loader, name.as_deref(), |event| {
                let _ = progress.send(event);
            })?;
            Ok(MigratedInstance {
                state: lib.state()?,
                migration,
            })
        }),
    )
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
async fn set_instance_sort(instance_sort: InstanceSort) -> Reply<LibraryState> {
    worker(move |lib| {
        lib.update_settings(|s| s.instance_sort = instance_sort)?;
        lib.state()
    })
    .await
}

#[tauri::command]
async fn set_settings(
    app: AppHandle,
    default_memory_mib: NonZeroU32,
    sync_game_options: bool,
    fullscreen: Option<bool>,
    discord_rpc: Option<bool>,
    rename_policy: Option<RenamePolicy>,
    check_mod_updates: bool,
    minimize_when_idle: bool,
) -> Reply<LibraryState> {
    blocking(move || {
        app.state::<discord::Presence>().sync_settings(|lib| {
            lib.update_settings(|s| {
                s.default_memory_mib = default_memory_mib;
                s.sync_game_options = sync_game_options;
                s.fullscreen = fullscreen;
                s.check_mod_updates = check_mod_updates;
                s.minimize_when_idle = minimize_when_idle;
                if let Some(enabled) = discord_rpc {
                    s.discord_rpc = enabled;
                }
                if let Some(policy) = rename_policy {
                    s.rename_policy = policy;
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
async fn instance_banner(id: Uuid, kind: Option<BannerKind>) -> Reply<Response> {
    worker(move |lib| {
        let bytes = match lib.banner_of(id, kind.unwrap_or_default())? {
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
    let kind = match request
        .headers()
        .get("gmfn-banner-kind")
        .map(|header| header.to_str())
        .transpose()
        .map_err(|_| "Некорректный тип шапки".to_owned())?
    {
        None | Some("hero") => BannerKind::Hero,
        Some("thumbnail") => BannerKind::Thumbnail,
        Some(_) => return Err("Некорректный тип шапки".into()),
    };
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err("Не удалось прочитать изображение шапки".into());
    };
    let bytes = bytes.clone();
    worker(move |lib| lib.set_banner_bytes_of(id, kind, &bytes)).await
}

#[tauri::command]
async fn reset_instance_banner(id: Uuid, kind: Option<BannerKind>) -> Reply<()> {
    worker(move |lib| lib.set_banner_of(id, kind.unwrap_or_default(), None)).await
}

#[derive(Default)]
struct ActiveOperations {
    active: usize,
    exit_code: Option<i32>,
    games: HashMap<Uuid, Arc<AtomicBool>>,
    prism_import: Option<Arc<AtomicBool>>,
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
async fn launch_instance(
    app: AppHandle,
    id: Uuid,
    progress: Channel<LaunchProgress>,
) -> Reply<Option<updates::Report>> {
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
            let send = |event| {
                let _ = progress.send(event);
            };
            let result = launch_with_session(lib, id, send, Some(&stop), |game| {
                handle.state::<discord::Presence>().playing(game)
            });
            let Err(error) = result else { return Ok(None) };
            let Some(failure) = error.downcast_ref::<ModFailure>() else {
                return Err(error);
            };
            let state = lib.state()?;
            if !state.instance(id)?.checks_mod_updates(&state.settings) {
                return Err(error);
            }
            let report = updates::repair(lib, id, failure, send)
                .map_err(|e| anyhow::anyhow!("{error:#}\nОшибка подбора версий: {e:#}"))?;
            if report.updates.is_empty() {
                return Err(anyhow::anyhow!(
                    "{error:#}\nПодходящих замен не найдено. {}",
                    report.warnings.join(" ")
                ));
            }
            Ok(Some(report))
        }),
    )
    .await;
    sessions.lock().unwrap().games.remove(&id);
    result
}

#[tauri::command]
fn set_webview_background(window: tauri::WebviewWindow, background: bool) -> Reply<()> {
    #[cfg(windows)]
    window
        .with_webview(move |webview| {
            use webview2_com::Microsoft::Web::WebView2::Win32::{
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL, ICoreWebView2_19,
            };
            use windows_core::Interface;

            let level = if background {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
            } else {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
            };
            // Older WebView2 runtimes may not expose the memory target.
            unsafe {
                if let Ok(core) = webview.controller().CoreWebView2()
                    && let Ok(core) = core.cast::<ICoreWebView2_19>()
                {
                    let _ = core.SetMemoryUsageTargetLevel(level);
                }
            }
        })
        .map_err(|error| error.to_string())?;
    #[cfg(not(windows))]
    let _ = (window, background);
    Ok(())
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
            launcher_version,
            launch_bedrock,
            bedrock_banner,
            release_notes,
            open_release_page,
            library_state,
            data_directory,
            pick_data_directory,
            change_data_directory,
            select_instance,
            rename_instance,
            remove_instance,
            set_instance_memory,
            set_mod_update_check,
            set_instance_pinned,
            instance_mods,
            set_instance_mod_enabled,
            open_game_dir,
            sharing::share_instance,
            sharing::share_pack,
            sharing::preview_pack,
            sharing::import_pack,
            sharing::pick_pack_files,
            sharing::review_mods,
            sharing::trust_mod,
            sharing::startup_pack_link,
            catalog,
            features::loader_game_versions,
            add_instance,
            import_prism_instance,
            cancel_prism_import,
            migrate_instance,
            set_filters,
            set_instance_sort,
            set_settings,
            set_webview_background,
            set_nickname,
            instance_banner,
            set_instance_banner,
            reset_instance_banner,
            features::content_search,
            features::browse_curseforge,
            features::curse_pack_versions,
            features::curse_categories,
            features::curse_project_page,
            features::install_catalog_pack,
            features::open_project,
            features::curseforge_versions,
            features::content_install,
            features::content_install_draft,
            features::content_updates,
            features::mod_history,
            features::apply_content_versions,
            features::content_files,
            features::content_project_cards,
            features::content_toggle,
            features::set_mod_update_excluded,
            features::content_remove,
            features::select_account,
            features::remove_account,
            features::ely_login,
            features::open_ely_skins,
            features::microsoft_login,
            features::open_microsoft_verification,
            features::cancel_microsoft_login,
            features::open_curseforge,
            features::open_wardrobe,
            features::wardrobe_state,
            features::minecraft_appearance,
            features::minecraft_skin,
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
