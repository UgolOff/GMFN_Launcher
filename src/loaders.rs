use crate::catalog::{
    Artifact, VersionDetails, copy_and_hash, fetch_verified, fetch_verified_bounded, is_sha1,
};
use crate::install::{Report, batch};
use crate::launch::LaunchProgress;
use crate::manifest::{Arguments, LibraryDownloads, Platform, Rule};
use crate::remote::{self, allowed_url, bytes, identifier, json};
use crate::storage::{relative, replace_file};
use anyhow::{Context, Result, ensure};
use reqwest::StatusCode;
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const META: &str = "https://launcher-meta.modrinth.com";
const HOSTS: &[&str] = &[
    "maven.fabricmc.net",
    "maven.quiltmc.org",
    "maven.minecraftforge.net",
    "maven.neoforged.net",
    "libraries.minecraft.net",
    "repo.maven.apache.org",
    "launcher-meta.modrinth.com",
];

#[derive(Debug, Clone, Copy, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LoaderKind {
    Fabric,
    Quilt,
    Forge,
    Neoforge,
}

impl LoaderKind {
    pub fn slug(self) -> &'static str {
        match self {
            Self::Fabric => "fabric",
            Self::Quilt => "quilt",
            Self::Forge => "forge",
            Self::Neoforge => "neoforge",
        }
    }
    pub(crate) fn curse_id(self) -> u8 {
        match self {
            Self::Forge => 1,
            Self::Fabric => 4,
            Self::Quilt => 5,
            Self::Neoforge => 6,
        }
    }
    fn meta(self) -> Option<&'static str> {
        match self {
            Self::Fabric => Some("https://meta.fabricmc.net/v2"),
            Self::Quilt => Some("https://meta.quiltmc.org/v3"),
            _ => None,
        }
    }
    fn profile_url(self, mc: &str, version: &str) -> Option<String> {
        self.meta()
            .map(|meta| format!("{meta}/versions/loader/{mc}/{version}/profile/json"))
    }
    fn family(self) -> &'static str {
        if self == Self::Neoforge {
            "neo"
        } else {
            self.slug()
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Loader {
    pub kind: LoaderKind,
    pub version: String,
}

impl Loader {
    pub(crate) fn verify_pin(&self, mc: &str) -> Result<()> {
        self.check_pin(&remote::client()?, mc)
    }

    fn check_pin(&self, http: &Client, mc: &str) -> Result<()> {
        identifier(mc)?;
        let version = identifier(&self.version)?;
        let kind = self.kind.slug();
        let available = if let Some(url) = self.kind.profile_url(mc, version) {
            // Unobfuscated Minecraft can have placeholder mappings or no mappings at all.
            match json::<Profile>(http.get(url)) {
                Ok(profile) => {
                    profile.inherits_from == mc
                        && profile.id == format!("{kind}-loader-{version}-{mc}")
                }
                Err(error)
                    if matches!(
                        error
                            .downcast_ref::<reqwest::Error>()
                            .and_then(reqwest::Error::status),
                        Some(StatusCode::BAD_REQUEST | StatusCode::NOT_FOUND)
                    ) =>
                {
                    false
                }
                Err(error) => {
                    return Err(error).with_context(|| {
                        format!(
                            "Не удалось проверить загрузчик {kind} {version} для Minecraft {mc}"
                        )
                    });
                }
            }
        } else {
            let versions: ForgeVersions =
                json(http.get(format!("{META}/{}/v0/manifest.json", self.kind.family())))?;
            versions
                .games
                .iter()
                .any(|g| g.id == mc && g.loaders.iter().any(|l| l.id == version))
        };
        ensure!(
            available,
            "Нет загрузчика {kind} {version} для Minecraft {mc}"
        );
        Ok(())
    }
}

#[derive(Deserialize)]
struct MetaVersion {
    version: String,
    #[serde(default)]
    stable: bool,
}
#[derive(Deserialize)]
struct ForgeVersions {
    #[serde(rename = "gameVersions")]
    games: Vec<ForgeGame>,
}
#[derive(Deserialize)]
struct ForgeGame {
    id: String,
    loaders: Vec<ForgeVersion>,
}
#[derive(Deserialize)]
struct ForgeVersion {
    id: String,
    stable: bool,
}

pub fn supported_games(kind: LoaderKind) -> Result<Vec<String>> {
    let http = remote::client()?;
    let timeout = std::time::Duration::from_secs(15);
    if let Some(meta) = kind.meta() {
        let games: Vec<MetaVersion> =
            json(http.get(format!("{meta}/versions/game")).timeout(timeout))?;
        return Ok(games.into_iter().map(|game| game.version).collect());
    }
    let manifest: ForgeVersions = json(
        http.get(format!("{META}/{}/v0/manifest.json", kind.family()))
            .timeout(timeout),
    )?;
    Ok(manifest
        .games
        .into_iter()
        .filter(|game| !game.loaders.is_empty())
        .map(|game| game.id)
        .collect())
}

/// Pin a published loader before committing the instance. Unsupported combinations never create a card.
pub fn resolve(kind: LoaderKind, mc: &str) -> Result<Loader> {
    identifier(mc)?;
    let http = remote::client()?;
    let unavailable = || format!("Нет версии {} для Minecraft {mc}", kind.slug());
    let version = match kind {
        LoaderKind::Quilt => {
            let url = "https://maven.quiltmc.org/repository/release/org/quiltmc/quilt-loader/maven-metadata.xml";
            let xml = String::from_utf8(bytes(remote::success(http.get(url))?, 1024 * 1024)?)?;
            regex::Regex::new(r"<version>([0-9]+\.[0-9]+\.[0-9]+)</version>")?
                .captures_iter(&xml)
                .last()
                .with_context(unavailable)?[1]
                .to_owned()
        }
        LoaderKind::Fabric => {
            let meta = kind.meta().unwrap();
            let versions: Vec<MetaVersion> = json(http.get(format!("{meta}/versions/loader")))?;
            versions
                .into_iter()
                .min_by_key(|v| !v.stable)
                .with_context(unavailable)?
                .version
        }
        LoaderKind::Forge | LoaderKind::Neoforge => {
            let all: ForgeVersions =
                json(http.get(format!("{META}/{}/v0/manifest.json", kind.family())))?;
            all.games
                .into_iter()
                .find(|g| g.id == mc)
                .and_then(|g| {
                    g.loaders
                        .into_iter()
                        .min_by_key(|v| (!v.stable, v.id.contains("beta")))
                })
                .with_context(unavailable)?
                .id
        }
    };
    identifier(&version)?;
    let loader = Loader { kind, version };
    if kind.meta().is_some() {
        loader.check_pin(&http, mc)?;
    }
    Ok(loader)
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Profile {
    id: String,
    inherits_from: String,
    main_class: String,
    arguments: Option<Arguments>,
    minecraft_arguments: Option<String>,
    libraries: Vec<LibraryJar>,
}

#[derive(Deserialize, Serialize)]
struct LibraryJar {
    name: String,
    url: Option<String>,
    downloads: Option<LibraryDownloads>,
    sha1: Option<String>,
    size: Option<u64>,
    rules: Option<Vec<Rule>>,
}

#[derive(Deserialize, Serialize)]
struct Installed {
    profile: Profile,
    // Installer processors create additional files outside the launch classpath (e.g. NeoForge's patched client).
    #[serde(default)]
    processed: BTreeMap<String, String>,
}

pub(crate) struct LoaderLaunch {
    pub version: String,
    pub libraries: PathBuf,
    pub jars: Vec<PathBuf>,
    pub client: PathBuf,
    pub extra_arguments: Option<Arguments>,
}

fn artifact_path(coordinate: &str) -> Result<String> {
    let (coordinate, ext) = coordinate.split_once('@').unwrap_or((coordinate, "jar"));
    let parts: Vec<_> = coordinate.split(':').collect();
    ensure!(
        matches!(parts.len(), 3 | 4),
        "Некорректная координата Maven: {coordinate}"
    );
    for part in &parts {
        identifier(part)?;
    }
    identifier(ext)?;
    let (group, artifact, version) = (parts[0].replace('.', "/"), parts[1], parts[2]);
    let classifier = parts.get(3).map(|c| format!("-{c}")).unwrap_or_default();
    let path = format!("{group}/{artifact}/{version}/{artifact}-{version}{classifier}.{ext}");
    relative(&path)?;
    Ok(path)
}

fn maven_download(
    http: &Client,
    url: &str,
    path: &Path,
    hash: Option<&str>,
    size: Option<u64>,
) -> Result<()> {
    let url = allowed_url(url, HOSTS)?;
    let mut sidecar = path.as_os_str().to_owned();
    sidecar.push(".sha1");
    let sidecar = PathBuf::from(sidecar);
    let hash = match hash {
        Some(h) => h.to_owned(),
        None => {
            if let Ok(h) = fs::read_to_string(&sidecar)
                && is_sha1(&h)
            {
                h
            } else {
                let response = http.get(format!("{url}.sha1")).send()?.error_for_status()?;
                let text = String::from_utf8(bytes(response, 512)?)?;
                let h = text
                    .split_whitespace()
                    .next()
                    .context("Maven не вернул SHA-1")?;
                ensure!(is_sha1(h), "Некорректная сумма Maven: {url}");
                replace_file(&sidecar, |f| Ok(f.write_all(h.as_bytes())?))?;
                h.to_owned()
            }
        }
    };
    let fetch = |address: &str| {
        fetch_verified_bounded(
            path,
            &hash,
            size,
            512 * 1024 * 1024,
            || Ok(http.get(address).send()?.error_for_status()?),
            |_| {},
        )
    };
    // Both sources must match the checksum from Quilt's own repository.
    if let Some(artifact) = url
        .as_str()
        .strip_prefix("https://maven.quiltmc.org/repository/release/")
        && fetch(&format!("{META}/maven/{artifact}")).is_ok()
    {
        return Ok(());
    }
    fetch(url.as_str()).with_context(|| format!("Не удалось подготовить {url}"))?;
    Ok(())
}

fn copy_client(client: &Path, target: &Path, artifact: &Artifact) -> Result<()> {
    fetch_verified(
        target,
        &artifact.sha1,
        Some(artifact.size),
        || Ok(File::open(client)?),
        |_| {},
    )?;
    Ok(())
}

fn forge_installer(
    http: &Client,
    root: &Path,
    loader: &Loader,
    details: &VersionDetails,
    java: &Path,
    client: &Path,
) -> Result<Installed> {
    let mc = &details.id;
    let version = &loader.version;
    let (repo, coordinate) = match loader.kind {
        LoaderKind::Neoforge if mc == "1.20.1" => (
            "https://maven.neoforged.net/releases",
            format!("net.neoforged:forge:{mc}-{version}:installer"),
        ),
        LoaderKind::Neoforge => (
            "https://maven.neoforged.net/releases",
            format!("net.neoforged:neoforge:{version}:installer"),
        ),
        _ => (
            "https://maven.minecraftforge.net",
            format!("net.minecraftforge:forge:{mc}-{version}:installer"),
        ),
    };
    let installer = root.join("installer.jar");
    maven_download(
        http,
        &format!("{repo}/{}", artifact_path(&coordinate)?),
        &installer,
        None,
        None,
    )?;
    let mut archive = zip::ZipArchive::new(File::open(&installer)?)?;
    let profile: Profile = serde_json::from_reader(archive.by_name("version.json")?)?;
    ensure!(
        profile.inherits_from == *mc,
        "Установщик предназначен для другой версии Minecraft"
    );
    drop(archive);
    copy_client(
        client,
        &root.join("versions").join(mc).join(format!("{mc}.jar")),
        &details.downloads.client,
    )?;
    let launcher_profile = root.join("launcher_profiles.json");
    if !launcher_profile.try_exists()? {
        replace_file(
            &launcher_profile,
            |f| Ok(f.write_all(b"{\"profiles\":{}}")?),
        )?;
    }
    let log = root.join("installer.log");
    let output = File::create(&log)?;
    let mut command = Command::new(java);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x08000000);
    let status = command
        .current_dir(root)
        .args(["-Djava.awt.headless=true", "-jar"])
        .arg(&installer)
        .arg("--installClient")
        .arg(root)
        .env_remove("GMFN_CURSEFORGE_API_KEY")
        .stdin(Stdio::null())
        .stderr(output.try_clone()?)
        .stdout(output)
        .status()?;
    ensure!(
        status.success(),
        "Установщик {} завершился с ошибкой. Журнал: {}",
        loader.kind.slug(),
        log.display()
    );
    let mut processed = BTreeMap::new();
    let libs = root.join("libraries");
    record_outputs(&libs, &libs, &mut processed)?;
    ensure!(!processed.is_empty(), "Установщик не создал библиотеки");
    Ok(Installed { profile, processed })
}

fn record_outputs(root: &Path, dir: &Path, out: &mut BTreeMap<String, String>) -> Result<()> {
    for item in fs::read_dir(dir)? {
        let item = item?;
        let path = item.path();
        if item.file_type()?.is_dir() {
            record_outputs(root, &path, out)?;
        } else if item.file_type()?.is_file() {
            out.insert(
                path.strip_prefix(root)?
                    .to_string_lossy()
                    .replace('\\', "/"),
                file_hash(&path)?,
            );
        }
    }
    Ok(())
}

fn file_hash(path: &Path) -> Result<String> {
    Ok(copy_and_hash(File::open(path)?, io::sink(), u64::MAX, |_| {})?.1)
}

fn prepare_profile(
    http: &Client,
    root: &Path,
    loader: &Loader,
    details: &VersionDetails,
    java: &Path,
    client: &Path,
) -> Result<Installed> {
    let mc = identifier(&details.id)?;
    let ver = identifier(&loader.version)?;
    let cache = root.join("profile.json");
    if cache.try_exists()? {
        let installed: Installed = serde_json::from_reader(File::open(&cache)?)?;
        let mut intact = true;
        for (name, hash) in &installed.processed {
            let path = root.join("libraries").join(relative(name)?);
            if !path.try_exists()? || file_hash(&path)? != *hash {
                intact = false;
                break;
            }
        }
        if intact {
            return Ok(installed);
        }
    }
    let profile_url = loader.kind.profile_url(mc, ver).or_else(|| {
        // Pre-1.13 installers have no headless client mode; Modrinth publishes their resolved client profiles.
        (loader.kind == LoaderKind::Forge
            && mc
                .strip_prefix("1.")
                .and_then(|v| v.split('.').next()?.parse::<u32>().ok())
                .is_some_and(|v| v <= 12))
        .then(|| format!("{META}/forge/v0/versions/{ver}.json"))
    });
    let installed = match profile_url {
        Some(url) => Installed {
            profile: json(http.get(url))?,
            processed: BTreeMap::new(),
        },
        None => forge_installer(http, root, loader, details, java, client)?,
    };
    ensure!(
        installed.profile.inherits_from == mc,
        "Профиль загрузчика предназначен для другой версии"
    );
    replace_file(&cache, |f| Ok(serde_json::to_writer(f, &installed)?))?;
    Ok(installed)
}

fn library_key(name: &str) -> Vec<&str> {
    name.split(':')
        .enumerate()
        .filter_map(|(i, s)| (i != 2).then_some(s))
        .collect()
}

pub(crate) fn prepare(
    loader: &Loader,
    folder: &Path,
    details: &mut VersionDetails,
    java: &Path,
    client: &Path,
    platform: &Platform,
    report: &Report<'_>,
) -> Result<LoaderLaunch> {
    report(LaunchProgress::new("Установка загрузчика", 0, 0));
    let http = remote::client()?;
    let root = folder.join("loader");
    fs::create_dir_all(&root)?;
    let Installed { profile, processed } =
        prepare_profile(&http, &root, loader, details, java, client)?;
    ensure!(
        profile.inherits_from == details.id,
        "Профиль загрузчика не соответствует сборке"
    );
    identifier(&profile.id)?;
    let libraries = root.join("libraries");
    let mut jobs = Vec::new();
    let mut jars = Vec::new();
    let mut overrides = HashSet::new();
    for jar in &profile.libraries {
        if !platform.allows(jar.rules.as_deref())? {
            continue;
        }
        let artifact = jar.downloads.as_ref().and_then(|d| d.artifact.as_ref());
        let name = match artifact {
            Some(a) => a.path.clone(),
            None => artifact_path(&jar.name)?,
        };
        let path = libraries.join(relative(&name)?);
        if let Some(a) = artifact
            && !a.file.url.is_empty()
        {
            jobs.push((
                path.clone(),
                a.file.url.clone(),
                Some(a.file.sha1.as_str()),
                Some(a.file.size),
            ));
        } else if !processed.contains_key(&name) {
            let base = jar
                .url
                .as_deref()
                .unwrap_or("https://libraries.minecraft.net/")
                .trim_end_matches('/');
            jobs.push((
                path.clone(),
                format!("{base}/{name}"),
                jar.sha1.as_deref(),
                jar.size,
            ));
        }
        overrides.insert(library_key(&jar.name));
        if !jars.contains(&path) {
            jars.push(path);
        }
    }
    batch(
        "Библиотеки загрузчика",
        &jobs,
        report,
        |(path, url, hash, size)| maven_download(&http, url, path, *hash, *size),
    )?;
    details
        .libraries
        .retain(|lib| !overrides.contains(&library_key(&lib.name)));
    details.main_class = profile.main_class;
    if let Some(args) = profile.minecraft_arguments {
        details.minecraft_arguments = Some(args);
        details.arguments = None;
    }
    let projected = root
        .join("versions")
        .join(&profile.id)
        .join(format!("{}.jar", profile.id));
    copy_client(client, &projected, &details.downloads.client)?;
    Ok(LoaderLaunch {
        version: profile.id,
        libraries,
        jars,
        client: projected,
        extra_arguments: profile.arguments,
    })
}
