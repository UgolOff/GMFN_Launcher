#![cfg(all(windows, target_arch = "x86_64"))]

mod files;

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signature, VerifyingKey};
use reqwest::{Url, blocking::Client, redirect};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub use files::{apply, cleanup, prepare, spawn_apply};

pub const STARTER: &str = "GMFN-Launcher.exe";
pub const DESKTOP: &str = "gmfn-desktop.exe";
pub const UNINSTALLER: &str = "GMFN-Uninstall.exe";
const DLL: &str = "WebView2Loader.dll";
const ASSETS: [&str; 3] = [DLL, DESKTOP, STARTER];
const INDEX: &str = "update-win-x64.json";
const RELEASES: &str = "https://github.com/UgolOff/GMFN_Launcher_Releases/releases";
const INDEX_LIMIT: u64 = 16 * 1024;
const ASSET_LIMIT: u64 = 256 * 1024 * 1024;
const PUBLIC_KEY: &str = include_str!("../public-key.txt");

pub const WORK_DIR: &str = ".gmfn-update";
pub const APPLY_PREFIX: &str = "apply-";
pub const PENDING: &str = "pending";
pub const PREPARE_PREFIX: &str = "prepare-";
pub const APPLY_ARG: &str = "--gmfn-apply";
pub const RESULT_ENV: &str = "GMFN_UPDATE_RESULT";
pub const SESSIONS_LOCK: &str = "sessions.lock";
pub const UPDATE_LOCK: &str = "update.lock";

pub fn show_error(error: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};
    let wide = |value: &str| value.encode_utf16().chain([0]).collect::<Vec<_>>();
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            wide(error).as_ptr(),
            wide("GMFN Launcher").as_ptr(),
            MB_ICONERROR,
        );
    }
}

#[derive(Clone)]
pub struct Release {
    pub version: Version,
    manifest: Manifest,
    signed_index: Vec<u8>,
}

#[derive(Clone, Deserialize)]
struct Manifest {
    version: Version,
    files: Vec<Asset>,
}

#[derive(Clone, Deserialize)]
struct Asset {
    name: String,
    size: u64,
    sha256: String,
}

#[derive(Deserialize)]
struct SignedIndex {
    payload: String,
    signature: String,
}

#[derive(Clone, Copy, Serialize)]
pub struct Progress {
    pub completed: u64,
    pub total: u64,
}

pub fn installed_directory(exe: &Path) -> Option<&Path> {
    let install = exe.parent()?;
    install.join(UNINSTALLER).is_file().then_some(install)
}

pub fn update_directory(install: &Path) -> Result<PathBuf> {
    let dir = install.join(WORK_DIR);
    match fs::create_dir(&dir) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error).context("Не удалось открыть папку обновлений"),
    }
    ensure!(
        fs::symlink_metadata(&dir)?.is_dir() && !is_reparse_point(&dir)?,
        "Папка обновлений не должна быть ссылкой"
    );
    Ok(dir)
}

pub fn lock_file(work: &Path, name: &str) -> Result<File> {
    let path = work.join(name);
    match fs::symlink_metadata(&path) {
        Ok(metadata) => ensure!(
            metadata.is_file() && !is_reparse_point(&path)?,
            "Недопустимый файл блокировки"
        ),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    Ok(OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?)
}

pub fn lock_for(file: &File, timeout: Duration) -> Result<bool> {
    let until = Instant::now() + timeout;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(true),
            Err(TryLockError::WouldBlock) if Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(60));
            }
            Err(TryLockError::WouldBlock) => return Ok(false),
            Err(TryLockError::Error(error)) => return Err(error.into()),
        }
    }
}

pub fn check(install: &Path, launcher_version: &str) -> Result<Option<Release>> {
    let bytes = bounded_bytes(
        github_client(Duration::from_secs(3))?
            .get(format!("{RELEASES}/latest/download/{INDEX}"))
            .send()?
            .error_for_status()?,
    )?;
    let release = verify(bytes)?;
    let current: Version = launcher_version.parse()?;
    Ok(
        (release.version > current && is_newer(&release, installed_release(install).as_ref()))
            .then_some(release),
    )
}

fn is_newer(release: &Release, installed: Option<&Release>) -> bool {
    installed.is_none_or(|local| release.version > local.version)
}

fn github_client(timeout: Duration) -> Result<Client> {
    Ok(Client::builder()
        .https_only(true)
        .user_agent("GMFN Launcher Updater")
        .connect_timeout(Duration::from_secs(3))
        .timeout(timeout)
        .redirect(redirect::Policy::custom(|attempt| {
            if attempt.previous().len() < 5 && github_download_url(attempt.url()) {
                attempt.follow()
            } else {
                attempt.error("Неизвестный адрес загрузки GitHub Releases")
            }
        }))
        .build()?)
}

fn github_download_url(url: &Url) -> bool {
    url.scheme() == "https"
        && matches!(
            url.host_str(),
            Some(
                "github.com"
                    | "release-assets.githubusercontent.com"
                    | "objects.githubusercontent.com"
            )
        )
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
}

fn installed_release(install: &Path) -> Option<Release> {
    read_index(&install.join(INDEX)).ok()
}

fn is_reparse_point(path: &Path) -> io::Result<bool> {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    Ok(fs::symlink_metadata(path)?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0)
}

fn read_index(path: &Path) -> Result<Release> {
    verify(bounded_bytes(File::open(path)?)?)
}

fn bounded_bytes(reader: impl Read) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(INDEX_LIMIT + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= INDEX_LIMIT,
        "Список обновления слишком велик"
    );
    Ok(bytes)
}

fn verify(bytes: Vec<u8>) -> Result<Release> {
    let key: [u8; 32] = STANDARD
        .decode(PUBLIC_KEY.trim())?
        .try_into()
        .map_err(|_| anyhow::anyhow!("Неверный ключ обновлений"))?;
    verify_with_key(bytes, &VerifyingKey::from_bytes(&key)?)
}

fn verify_with_key(bytes: Vec<u8>, key: &VerifyingKey) -> Result<Release> {
    let index: SignedIndex = serde_json::from_slice(&bytes)?;
    let payload = STANDARD.decode(index.payload)?;
    let signature = Signature::from_slice(&STANDARD.decode(index.signature)?)?;
    key.verify_strict(&payload, &signature)
        .context("Не удалось проверить подпись обновления")?;
    let manifest: Manifest = serde_json::from_slice(&payload)?;
    ensure!(
        manifest.version.pre.is_empty() && manifest.version.build.is_empty(),
        "Неизвестный формат версии обновления"
    );
    ensure!(
        manifest.files.len() == ASSETS.len(),
        "Неполный список файлов обновления"
    );
    for name in ASSETS {
        let mut entries = manifest.files.iter().filter(|file| file.name == name);
        let Some(file) = entries.next() else {
            bail!("В обновлении отсутствует {name}");
        };
        ensure!(entries.next().is_none(), "Дубликат файла {name}");
        ensure!(
            (1..=ASSET_LIMIT).contains(&file.size)
                && file.sha256.len() == 64
                && file.sha256.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "Некорректное описание файла {name}"
        );
    }
    Ok(Release {
        version: manifest.version.clone(),
        manifest,
        signed_index: bytes,
    })
}
