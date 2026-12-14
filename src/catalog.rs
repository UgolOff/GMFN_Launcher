use crate::manifest::{Arguments, GameLibrary, Logging, NamedArtifact};
use crate::storage::replace_file;
use anyhow::{Context, Result, ensure};
use reqwest::blocking::{Client, Response};
use reqwest::{Url, redirect};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::fs::File;
use std::io::{self, BufReader, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

const MANIFEST: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
const MAX_JSON: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct VersionFilters {
    pub snapshots: bool,
    pub betas: bool,
    pub alphas: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogEntry {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub release_time: String,
    url: String,
    sha1: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct VersionCatalog {
    pub versions: Vec<CatalogEntry>,
}

impl VersionCatalog {
    pub fn find(&self, id: &str) -> Result<&CatalogEntry> {
        self.versions
            .iter()
            .find(|entry| entry.id == id)
            .with_context(|| format!("Версия {id} отсутствует в каталоге Mojang"))
    }

    pub fn visible<'a>(
        &'a self,
        filters: &'a VersionFilters,
    ) -> impl Iterator<Item = &'a CatalogEntry> {
        self.versions
            .iter()
            .filter(move |entry| match entry.kind.as_str() {
                "snapshot" => filters.snapshots,
                "old_beta" => filters.betas,
                "old_alpha" => filters.alphas,
                _ => true,
            })
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogSnapshot {
    pub catalog: VersionCatalog,
    /// Present when the last good catalog was used because refreshing failed.
    pub refresh_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JavaRequirement {
    pub component: String,
    pub major_version: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Artifact {
    pub size: u64,
    pub sha1: String,
    pub url: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct VersionDownloads {
    pub client: Artifact,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionDetails {
    pub id: String,
    pub main_class: String,
    pub java_version: Option<JavaRequirement>,
    pub downloads: VersionDownloads,
    #[serde(rename = "type")]
    pub kind: String,
    pub(crate) asset_index: NamedArtifact,
    pub(crate) libraries: Vec<GameLibrary>,
    pub(crate) arguments: Option<Arguments>,
    pub(crate) minecraft_arguments: Option<String>,
    pub(crate) logging: Option<Logging>,
}

impl VersionDetails {
    pub fn required_java(&self) -> JavaRequirement {
        self.java_version
            .clone()
            .unwrap_or_else(|| JavaRequirement {
                component: "jre-legacy".into(),
                major_version: 8,
            })
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadProgress {
    pub received_bytes: u64,
    pub total_bytes: Option<u64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedFile {
    pub path: PathBuf,
    pub reused: bool,
}

pub struct Mojang {
    pub(crate) cache: PathBuf,
    client: Client,
}

impl Mojang {
    pub fn new(data_root: &Path) -> Result<Self> {
        let client = Client::builder()
            .https_only(true)
            .redirect(redirect::Policy::custom(|attempt| {
                if attempt.previous().len() < 5 && official_url(attempt.url()) {
                    attempt.follow()
                } else {
                    attempt.error("Недопустимое перенаправление при загрузке Mojang")
                }
            }))
            .user_agent(concat!("GMFNLauncher/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(120))
            .build()?;
        Ok(Self {
            cache: data_root.join("cache"),
            client,
        })
    }

    fn get(&self, url: &str) -> Result<Response> {
        let url = Url::parse(url)?;
        ensure!(
            official_url(&url),
            "Ожидался официальный HTTPS-адрес Mojang"
        );
        let response = self.client.get(url).send()?;
        ensure!(
            response.status().is_success(),
            "{}: HTTP {}",
            response.url(),
            response.status()
        );
        Ok(response)
    }

    pub fn cached_catalog(&self) -> Result<VersionCatalog> {
        let file = File::open(self.cache.join("catalog.json"))
            .context("Нет сохранённого каталога Mojang")?;
        parse_catalog(&read_json_bytes(file)?)
    }

    /// Starting an installed instance does not need a catalog refresh or a network timeout.
    pub fn entry(&self, id: &str) -> Result<CatalogEntry> {
        if let Ok(catalog) = self.cached_catalog()
            && let Ok(entry) = catalog.find(id)
        {
            return Ok(entry.clone());
        }
        Ok(self.refresh_catalog()?.catalog.find(id)?.clone())
    }

    pub(crate) fn json<T: serde::de::DeserializeOwned>(&self, url: &str) -> Result<T> {
        Ok(serde_json::from_slice(&read_json_bytes(self.get(url)?)?)?)
    }

    pub(crate) fn download(&self, artifact: &Artifact, path: &Path) -> Result<()> {
        fetch_verified(
            path,
            &artifact.sha1,
            Some(artifact.size),
            || self.get(&artifact.url),
            |_| {},
        )
        .with_context(|| format!("Не удалось подготовить {}", path.display()))?;
        Ok(())
    }

    pub fn catalog(&self) -> Result<CatalogSnapshot> {
        if self.catalog_is_fresh()
            && let Ok(catalog) = self.cached_catalog()
        {
            return Ok(CatalogSnapshot {
                catalog,
                refresh_error: None,
            });
        }
        self.refresh_catalog()
    }

    pub fn catalog_is_fresh(&self) -> bool {
        std::fs::metadata(self.cache.join("catalog.json"))
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age < Duration::from_secs(15 * 60))
    }

    fn refresh_catalog(&self) -> Result<CatalogSnapshot> {
        let fresh = self
            .get(MANIFEST)
            .and_then(read_json_bytes)
            .and_then(|bytes| Ok((parse_catalog(&bytes)?, bytes)));
        match fresh {
            Ok((catalog, bytes)) => {
                replace_file(&self.cache.join("catalog.json"), |file| {
                    Ok(file.write_all(&bytes)?)
                })?;
                Ok(CatalogSnapshot {
                    catalog,
                    refresh_error: None,
                })
            }
            Err(error) => {
                let catalog = self
                    .cached_catalog()
                    .with_context(|| format!("Не удалось обновить каталог Mojang: {error:#}"))?;
                Ok(CatalogSnapshot {
                    catalog,
                    refresh_error: Some(format!("{error:#}")),
                })
            }
        }
    }

    pub fn version_details(&self, entry: &CatalogEntry) -> Result<VersionDetails> {
        let path = self.object_path("versions", &entry.sha1, "json")?;
        fetch_verified(&path, &entry.sha1, None, || self.get(&entry.url), |_| {})?;
        let file = File::open(path)?;
        let details: VersionDetails = serde_json::from_reader(BufReader::new(file))?;
        ensure!(
            details.id == entry.id,
            "ID версии в манифесте не совпадает с каталогом"
        );
        Ok(details)
    }

    /// Just the client JAR. Libraries, assets and a Java runtime are separate installation steps.
    pub fn cache_client(
        &self,
        details: &VersionDetails,
        progress: impl FnMut(DownloadProgress),
    ) -> Result<CachedFile> {
        let jar = &details.downloads.client;
        let path = self.object_path("clients", &jar.sha1, "jar")?;
        let reused = fetch_verified(
            &path,
            &jar.sha1,
            Some(jar.size),
            || self.get(&jar.url),
            progress,
        )?;
        Ok(CachedFile { path, reused })
    }

    fn object_path(&self, folder: &str, hash: &str, extension: &str) -> Result<PathBuf> {
        ensure!(is_sha1(hash), "Некорректный SHA-1 Mojang");
        Ok(self
            .cache
            .join(folder)
            .join(format!("{}.{extension}", hash.to_ascii_lowercase())))
    }
}

pub(crate) fn fetch_verified<R: Read>(
    path: &Path,
    hash: &str,
    size: Option<u64>,
    download: impl FnOnce() -> Result<R>,
    progress: impl FnMut(DownloadProgress),
) -> Result<bool> {
    fetch_verified_bounded(
        path,
        hash,
        size,
        size.unwrap_or(MAX_JSON),
        download,
        progress,
    )
}

pub(crate) fn fetch_verified_bounded<R: Read>(
    path: &Path,
    hash: &str,
    size: Option<u64>,
    limit: u64,
    download: impl FnOnce() -> Result<R>,
    mut progress: impl FnMut(DownloadProgress),
) -> Result<bool> {
    ensure!(is_sha1(hash), "Некорректный SHA-1 файла");
    match File::open(path) {
        Ok(file) => {
            let length = file.metadata()?.len();
            if length <= limit && size.is_none_or(|n| length == n) {
                let (_, digest) = copy_and_hash(file, io::sink(), limit, |_| {})?;
                if digest.eq_ignore_ascii_case(hash) {
                    progress(DownloadProgress {
                        received_bytes: length,
                        total_bytes: Some(length),
                    });
                    return Ok(true);
                }
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
    }
    let response = download()?;
    replace_file(path, |file| {
        let (length, digest) = copy_and_hash(response, file, limit, |n| {
            progress(DownloadProgress {
                received_bytes: n,
                total_bytes: size,
            });
        })?;
        ensure!(
            size.is_none_or(|n| n == length),
            "Размер загрузки не совпадает с манифестом"
        );
        ensure!(
            digest.eq_ignore_ascii_case(hash),
            "SHA-1 загрузки не совпадает с манифестом"
        );
        Ok(())
    })?;
    Ok(false)
}

fn read_json_bytes(input: impl Read) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    input.take(MAX_JSON + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= MAX_JSON, "Манифест превышает 16 МиБ");
    Ok(bytes)
}

fn parse_catalog(bytes: &[u8]) -> Result<VersionCatalog> {
    let catalog: VersionCatalog =
        serde_json::from_slice(bytes).context("Некорректный каталог Mojang")?;
    ensure!(
        !catalog.versions.is_empty(),
        "Mojang вернул пустой список версий"
    );
    ensure!(
        catalog
            .versions
            .iter()
            .all(|v| !v.id.is_empty() && is_sha1(&v.sha1)),
        "В каталоге Mojang есть запись без ID или корректного SHA-1"
    );
    Ok(catalog)
}

fn official_url(url: &Url) -> bool {
    let host = url.host_str().unwrap_or_default();
    url.scheme() == "https"
        && (host.ends_with(".mojang.com") || host.ends_with(".minecraft.net"))
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
}

pub(crate) fn is_sha1(hash: &str) -> bool {
    hash.len() == 40 && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(crate) fn copy_and_hash(
    mut input: impl Read,
    mut output: impl Write,
    limit: u64,
    mut progress: impl FnMut(u64),
) -> Result<(u64, String)> {
    let mut hash = Sha1::new();
    let mut buffer = [0_u8; 64 * 1024];
    let mut total = 0_u64;
    loop {
        let count = input.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        total += count as u64;
        ensure!(total <= limit, "Размер файла превышает ожидаемый");
        output.write_all(&buffer[..count])?;
        hash.update(&buffer[..count]);
        progress(total);
    }
    Ok((total, format!("{:x}", hash.finalize())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn interrupted_or_corrupt_download_is_never_published() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("client.jar");
        // SHA-1 of the bytes "abc".
        let hash = "a9993e364706816aba3e25717850c26c9cd0d89d";
        for bad in [b"a".as_slice(), b"abd", b"abcd"] {
            assert!(fetch_verified(&path, hash, Some(3), || Ok(bad), |_| {}).is_err());
            assert!(!path.exists());
        }
        fs::write(&path, b"old")?;
        assert!(fetch_verified(&path, hash, Some(3), || Ok(b"bad".as_slice()), |_| {}).is_err());
        assert_eq!(fs::read(&path)?, b"old");
        let mut received = 0;
        assert!(!fetch_verified(
            &path,
            hash,
            Some(3),
            || Ok(b"abc".as_slice()),
            |p| received = p.received_bytes
        )?);
        assert_eq!(received, 3);
        assert!(fetch_verified(
            &path,
            hash,
            Some(3),
            || -> Result<&[u8]> { panic!("cached file was downloaded again") },
            |_| {}
        )?);
        assert_eq!(fs::read_dir(dir.path())?.count(), 1);
        Ok(())
    }
}
