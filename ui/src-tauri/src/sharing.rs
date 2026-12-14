use super::{Reply, blocking, finish_before_exit, worker};
use gmfn_launcher::content::sharing::{self, ModReview, Pack, SharedPack};
use gmfn_launcher::library::LibraryState;
use std::path::PathBuf;
use tauri::{AppHandle, WebviewWindow};
use uuid::Uuid;

#[tauri::command]
pub async fn share_instance(id: Uuid) -> Reply<String> {
    worker(move |lib| sharing::export(lib, id)).await
}

#[tauri::command]
pub async fn share_pack(window: WebviewWindow, id: Uuid) -> Reply<SharedPack> {
    worker(move |lib| {
        sharing::export_with_archive(lib, id, || {
            rfd::FileDialog::new()
                .set_parent(&window)
                .set_title("Сохранить ZIP локальных файлов для получателя")
                .add_filter("ZIP", &["zip"])
                .set_file_name("gmfn-local.zip")
                .save_file()
        })
    })
    .await
}

#[tauri::command]
pub async fn preview_pack(link: String) -> Reply<Pack> {
    blocking(move || sharing::preview(&link)).await
}

#[tauri::command]
pub async fn import_pack(
    app: AppHandle,
    link: String,
    local_files: Vec<PathBuf>,
) -> Reply<LibraryState> {
    finish_before_exit(
        app,
        worker(move |lib| {
            sharing::import(lib, &link, &local_files)?;
            lib.state()
        }),
    )
    .await
}

#[tauri::command]
pub async fn pick_pack_files(window: WebviewWindow) -> Reply<Vec<PathBuf>> {
    blocking(move || {
        Ok(rfd::FileDialog::new()
            .set_parent(&window)
            .set_title("ZIP отправителя или отдельные локальные файлы из ссылки")
            .add_filter("Дополнения", &["jar", "zip"])
            .pick_files()
            .unwrap_or_default())
    })
    .await
}

#[tauri::command]
pub async fn review_mods(id: Uuid) -> Reply<Vec<ModReview>> {
    worker(move |lib| sharing::review_mods(lib, id)).await
}

#[tauri::command]
pub async fn trust_mod(id: Uuid, name: String, sha512: String) -> Reply<()> {
    worker(move |lib| sharing::trust_mod(lib, id, &name, &sha512)).await
}

#[tauri::command]
pub fn startup_pack_link() -> Option<String> {
    std::env::args_os()
        .nth(1)?
        .into_string()
        .ok()
        .filter(|s| s.starts_with("gmfn:"))
}

#[cfg(windows)]
pub fn register_protocol() -> anyhow::Result<()> {
    use winreg::{RegKey, enums::HKEY_CURRENT_USER};
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(r"Software\Classes\gmfn")?;
    key.set_value("", &"URL:GMFN Launcher")?;
    key.set_value("URL Protocol", &"")?;
    let (command, _) = key.create_subkey(r"shell\open\command")?;
    let executable = std::env::current_exe()?;
    #[cfg(target_arch = "x86_64")]
    let executable = gmfn_updater::installed_directory(&executable)
        .map(|dir| dir.join(gmfn_updater::STARTER))
        .unwrap_or(executable);
    command.set_value("", &format!("\"{}\" \"%1\"", executable.display()))?;
    Ok(())
}
