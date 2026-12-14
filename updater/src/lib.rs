#![cfg(all(windows, target_arch = "x86_64"))]

mod files;

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signature, VerifyingKey};
use reqwest::{Url, blocking::Client, header::LOCATION, redirect};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::{Duration, Instant};

pub use files::{apply, cleanup, prepare, spawn_apply};

pub const STARTER: &str = "GMFN-Launcher.exe";
pub const DESKTOP: &str = "gmfn-desktop.exe";
pub const UNINSTALLER: &str = "GMFN-Uninstall.exe";
const DLL: &str = "WebView2Loader.dll";
const ASSETS: [&str; 3] = [DLL, DESKTOP, STARTER];
const INDEX: &str = "update-win-x64.json";
const RELEASES: &str = "https://github.com/UgolOff/GMFN_Launcher/releases";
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
pub struct UpdateOffer {
    release: Release,
    index_url: Url,
}

impl UpdateOffer {
    pub fn label(&self) -> String {
        self.release.manifest.version.to_string()
    }
}

#[derive(Clone)]
struct Release {
    manifest: Manifest,
    signed_index: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Version(Vec<u64>);

impl FromStr for Version {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self> {
        ensure!(
            (3..=4).contains(&value.split('.').count())
                && value.split('.').all(|part| {
                    !part.is_empty()
                        && part.bytes().all(|byte| byte.is_ascii_digit())
                        && (part == "0" || !part.starts_with('0'))
                }),
            "Неверный номер версии"
        );
        let parts = value
            .split('.')
            .map(str::parse)
            .collect::<Result<Vec<u64>, _>>()
            .map_err(|_| anyhow::anyhow!("Неверный номер версии"))?;
        Ok(Self(parts))
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let parts = self.0.iter().map(u64::to_string).collect::<Vec<_>>();
        formatter.write_str(&parts.join("."))
    }
}

impl<'de> Deserialize<'de> for Version {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl serde::de::Visitor<'_> for Visitor {
            type Value = Version;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("номер версии")
            }

            fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Version, E> {
                value.parse().map_err(E::custom)
            }
        }
        deserializer.deserialize_str(Visitor)
    }
}

#[derive(Clone, Deserialize)]
struct Manifest {
    version: Version,
    #[serde(default)]
    build: u32,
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

pub fn check(install: &Path, launcher_version: &str) -> Result<Option<UpdateOffer>> {
    let client = github_client(Duration::from_secs(15))?;
    let download_index = |url: Url| {
        client
            .get(url)
            .send()
            .and_then(reqwest::blocking::Response::error_for_status)
            .map_err(reqwest::Error::without_url)
            .context("Не удалось получить список обновлений с GitHub")
    };
    let latest = download_index(latest_index_url())?;
    let index_url = latest
        .headers()
        .get(LOCATION)
        .filter(|_| latest.status().is_redirection())
        .context("GitHub не указал адрес последнего релиза")?
        .to_str()
        .context("Некорректный адрес релиза GitHub")?;
    let index_url = release_index_url(latest.url(), index_url)?;
    let release = bounded_bytes(download_index(index_url.clone())?)
        .and_then(verify)
        .context("Не удалось прочитать список обновлений")?;
    let current: Version = launcher_version.parse()?;
    Ok(
        should_offer(&release, &current, installed_release(install).as_ref())
            .then_some(UpdateOffer { release, index_url }),
    )
}

fn should_offer(release: &Release, current: &Version, installed: Option<&Release>) -> bool {
    let version = &release.manifest.version;
    let same_version =
        version == current && installed.is_some_and(|local| &local.manifest.version == current);
    (version > current || same_version) && is_newer(release, installed)
}

fn is_newer(release: &Release, installed: Option<&Release>) -> bool {
    let Manifest { version, build, .. } = &release.manifest;
    installed
        .is_none_or(|local| (version, *build) > (&local.manifest.version, local.manifest.build))
}

fn latest_index_url() -> Url {
    Url::parse(&format!("{RELEASES}/latest/download/{INDEX}")).expect("fixed GitHub Releases URL")
}

fn release_index_url(latest: &Url, location: &str) -> Result<Url> {
    let url = latest
        .join(location)
        .context("Некорректный адрес релиза GitHub")?;
    ensure!(
        url.query().is_none()
            && url.fragment().is_none()
            && url
                .as_str()
                .strip_prefix(&format!("{RELEASES}/download/"))
                .and_then(|path| path.strip_suffix(&format!("/{INDEX}")))
                .is_some_and(|tag| !tag.is_empty()),
        "Некорректный адрес релиза GitHub"
    );
    Ok(url)
}

fn github_client(timeout: Duration) -> Result<Client> {
    let latest = latest_index_url();
    Ok(Client::builder()
        .https_only(true)
        .user_agent("GMFN Launcher Updater")
        .connect_timeout(Duration::from_secs(8))
        .timeout(timeout)
        .redirect(redirect::Policy::custom(move |attempt| {
            // Keep the concrete release URL so Latest can change without mixing its files.
            if attempt.previous().last() == Some(&latest) {
                attempt.stop()
            } else if attempt.previous().len() < 5 && github_download_url(attempt.url()) {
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
        manifest,
        signed_index: bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_part_versions_are_ordered_above_three_part_versions() {
        let same: Version = "0.1.4".parse().unwrap();
        let patch: Version = "0.1.4.1".parse().unwrap();
        let next: Version = "0.1.5".parse().unwrap();

        assert!(patch > same);
        assert!(next > patch);
        assert!("0.1.4.1.2".parse::<Version>().is_err());
        assert!("0.01.4".parse::<Version>().is_err());
        assert!("0.1.x".parse::<Version>().is_err());
    }

    #[test]
    fn assets_use_the_tag_redirected_from_latest() {
        let latest = latest_index_url();
        let index = release_index_url(
            &latest,
            "/UgolOff/GMFN_Launcher/releases/download/v0.1.2a/update-win-x64.json",
        )
        .unwrap();
        assert_eq!(
            index.join(DESKTOP).unwrap().as_str(),
            format!("{RELEASES}/download/v0.1.2a/{DESKTOP}")
        );
        for location in [
            "https://github.com/another/repo/releases/download/v0.1.2a/update-win-x64.json",
            "https://other.example/UgolOff/GMFN_Launcher/releases/download/v0.1.2a/update-win-x64.json",
            "/UgolOff/GMFN_Launcher/releases/download/v0.1.2a?file=/update-win-x64.json",
        ] {
            assert!(release_index_url(&latest, location).is_err());
        }
    }
}
