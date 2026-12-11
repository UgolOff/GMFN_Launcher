use super::{Reply, blocking, finish_before_exit};
use anyhow::{Result, ensure};
use gmfn_updater as update;
use serde::Serialize;
use std::{fs::File, path::PathBuf, sync::Mutex};
use tauri::{
    App, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent, ipc::Channel,
};

pub struct Startup {
    dir: PathBuf,
    _session: File,
    offer: Mutex<Option<update::Release>>,
}

pub fn open_installation() -> Result<Option<Startup>> {
    let executable = std::env::current_exe()?;
    let Some(dir) = update::installed_directory(&executable) else {
        return Ok(None);
    };
    let work = update::update_directory(dir)?;
    let session = update::lock_file(&work, update::SESSIONS_LOCK)?;
    ensure!(
        session.try_lock_shared().is_ok(),
        "Дождитесь окончания обновления лаунчера"
    );
    Ok(Some(Startup {
        dir: dir.to_owned(),
        _session: session,
        offer: Mutex::new(None),
    }))
}

pub fn show(app: &App) -> Result<bool> {
    if app.state::<Option<Startup>>().is_none() {
        return Ok(false);
    }
    let window = WebviewWindowBuilder::new(app, "update", WebviewUrl::App("update.html".into()))
        .title("Обновления — GMFN Launcher")
        .inner_size(480.0, 290.0)
        .center()
        .resizable(false)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .no_redirection_bitmap(true)
        .build()?;
    let handle = app.handle().clone();
    window.on_window_event(move |event| {
        if let WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            handle.exit(0);
        }
    });
    Ok(true)
}

fn startup(window: &WebviewWindow) -> Reply<tauri::State<'_, Option<Startup>>> {
    if window.label() != "update" {
        return Err("Команда доступна в окне обновления".into());
    }
    Ok(window.state::<Option<Startup>>())
}

#[derive(Serialize)]
pub struct Check {
    version: Option<String>,
    error: Option<String>,
}

#[tauri::command]
pub async fn check_launcher_update(window: WebviewWindow) -> Reply<Check> {
    let state = startup(&window)?;
    let state = state.as_ref().ok_or("Лаунчер не установлен")?;
    if let Ok(error) = std::env::var(update::RESULT_ENV) {
        return Ok(Check {
            version: None,
            error: Some(error),
        });
    }
    let dir = state.dir.clone();
    let offer = blocking(move || update::check(&dir, env!("CARGO_PKG_VERSION")))
        .await
        .unwrap_or_else(|error| {
            eprintln!("Проверка обновлений: {error}");
            None
        });
    let version = offer.as_ref().map(|release| release.version.to_string());
    *state.offer.lock().unwrap() = offer;
    Ok(Check {
        version,
        error: None,
    })
}

#[tauri::command]
pub async fn install_launcher_update(
    window: WebviewWindow,
    progress: Channel<update::Progress>,
) -> Reply<()> {
    let state = startup(&window)?;
    let state = state.as_ref().ok_or("Лаунчер не установлен")?;
    let offer = state
        .offer
        .lock()
        .unwrap()
        .take()
        .ok_or("Нет доступного обновления")?;
    let dir = state.dir.clone();
    let release = offer.clone();
    let app = window.app_handle();
    let result = finish_before_exit(
        app.clone(),
        blocking(move || {
            let arguments = std::env::args_os().skip(1).collect::<Vec<_>>();
            update::prepare(&dir, &release, &arguments, |status| {
                let _ = progress.send(status);
            })
        }),
    )
    .await;
    if result.is_ok() {
        app.exit(0);
    } else {
        *state.offer.lock().unwrap() = Some(offer);
    }
    result
}

#[tauri::command]
pub fn open_launcher(window: WebviewWindow) -> Reply<()> {
    startup(&window)?;
    let main = window
        .get_webview_window("main")
        .ok_or("Главное окно не найдено")?;
    main.show().map_err(|error| error.to_string())?;
    let _ = main.set_focus();
    window.destroy().map_err(|error| error.to_string())
}
