#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(all(windows, target_arch = "x86_64"))]
use anyhow::{Context, Result, ensure};
#[cfg(all(windows, target_arch = "x86_64"))]
use gmfn_updater::*;
#[cfg(all(windows, target_arch = "x86_64"))]
use std::{ffi::OsString, fs, path::Path, process::Command, time::Duration};

#[cfg(all(windows, target_arch = "x86_64"))]
fn main() {
    if let Err(error) = run() {
        show_error(&format!("Не удалось открыть GMFN Launcher: {error:#}"));
        std::process::exit(1);
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn run() -> Result<()> {
    let executable = std::env::current_exe()?;
    let mut arguments = std::env::args_os().skip(1).collect::<Vec<_>>();
    if arguments
        .first()
        .is_some_and(|argument| argument == APPLY_ARG)
    {
        arguments.remove(0);
        let helper = executable.parent().context("Не найдена папка помощника")?;
        let work = helper.parent().context("Не найдена папка обновлений")?;
        ensure!(
            work.file_name().is_some_and(|name| name == WORK_DIR)
                && helper
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with(APPLY_PREFIX)),
            "Не найдена папка обновления GMFN Launcher"
        );
        let install = work.parent().context("Не найдена папка GMFN Launcher")?;
        ensure!(
            install.join(UNINSTALLER).is_file(),
            "Установка GMFN Launcher не найдена"
        );
        let error = apply_pending(install, work)?;
        return launch(install, &arguments, error);
    }

    let install = installed_directory(&executable).context("Установка GMFN Launcher не найдена")?;
    let work = update_directory(install)?;
    let guard = lock_file(&work, UPDATE_LOCK)?;
    if lock_for(&guard, Duration::from_secs(3))? {
        if work.join(PENDING).try_exists()? {
            return spawn_apply(install, &work, &arguments);
        }
        cleanup(&work);
    } else {
        ensure!(
            !work.join(PENDING).try_exists()?,
            "Дождитесь окончания обновления лаунчера"
        );
    }
    launch(install, &arguments, None)
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn apply_pending(install: &Path, work: &Path) -> Result<Option<String>> {
    let guard = lock_file(work, UPDATE_LOCK)?;
    ensure!(
        lock_for(&guard, Duration::from_secs(5))?,
        "Обновление уже выполняется"
    );
    let pending = work.join(PENDING);
    if !pending.try_exists()? {
        return Ok(None);
    }
    let sessions = lock_file(work, SESSIONS_LOCK)?;
    if !lock_for(&sessions, Duration::from_secs(6))? {
        let message =
            "Обновление не установлено: закройте другие окна GMFN Launcher и повторите попытку.";
        ensure!(!pending.join("backups").try_exists()?, "{message}");
        let _ = fs::remove_dir_all(pending);
        return Ok(Some(message.into()));
    }
    apply(install, &pending)
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn launch(install: &Path, arguments: &[OsString], error: Option<String>) -> Result<()> {
    let mut command = Command::new(install.join(DESKTOP));
    command
        .args(arguments)
        .current_dir(install)
        .env_remove(RESULT_ENV);
    if let Some(error) = error {
        command.env(RESULT_ENV, error);
    }
    command
        .spawn()
        .context("Не удалось запустить gmfn-desktop.exe")?;
    Ok(())
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn main() {
    eprintln!("GMFN Starter предназначен для Windows x64");
}
