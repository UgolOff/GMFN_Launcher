use crate::catalog::{Artifact, DownloadProgress, copy_and_hash, fetch_verified, is_sha1};
use crate::launch::{FileProgress, LaunchProgress};
use crate::library::{Instance, Library};
use crate::loaders::LoaderKind;
use crate::mods::{ContentKind, content_folder, content_folder_in, regular_file};
use crate::remote::{self, allowed_url, identifier, json};
use crate::services::Service;
use crate::storage::replace_file;
use anyhow::{Context, Result, bail, ensure};
use reqwest::Method;
use reqwest::blocking::{Client, RequestBuilder};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub mod cards;
pub mod migration;
pub mod packs;
pub mod prism;
pub mod sharing;
mod transaction;
pub mod updates;

pub(crate) fn recover_pending(folder: &Path) -> Result<()> {
    transaction::recover(folder)
}

use cards::ProjectCard;

const MODRINTH: &str = "https://api.modrinth.com/v2";
const CURSEFORGE: &str = "https://api.curseforge.com/v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Modrinth,
    Curseforge,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftItem {
    source: Source,
    kind: ContentKind,
    project_id: String,
    version_id: Option<String>,
    include_dependencies: bool,
}

#[derive(Serialize)]
pub struct Project {
    id: String,
    title: String,
    description: String,
}

struct Catalog<'a> {
    client: Client,
    source: Source,
    instance: &'a Instance,
    curse_key: Option<reqwest::header::HeaderValue>,
}

impl ContentKind {
    fn modrinth(self) -> &'static str {
        match self {
            Self::Mod => "mod",
            Self::Resourcepack => "resourcepack",
            Self::Shader => "shader",
        }
    }
    fn class_id(self) -> u32 {
        match self {
            Self::Mod => 6,
            Self::Resourcepack => 12,
            Self::Shader => 6552,
        }
    }
}

impl<'a> Catalog<'a> {
    fn new(lib: &Library, instance: &'a Instance, source: Source) -> Result<Self> {
        let curse_key = match source {
            Source::Modrinth => None,
            Source::Curseforge => Some(curse_key(lib)?),
        };
        Ok(Self {
            client: remote::client()?,
            source,
            instance,
            curse_key,
        })
    }

    fn loader(&self) -> Result<LoaderKind> {
        Ok(self
            .instance
            .loader
            .as_ref()
            .context("Для модов создайте сборку с загрузчиком")?
            .kind)
    }

    fn unavailable(&self, project: &str) -> String {
        let loader = self
            .instance
            .loader
            .as_ref()
            .map(|l| format!(" ({})", l.kind.slug()))
            .unwrap_or_default();
        format!(
            "Для {project} нет подходящего файла для Minecraft {}{loader}.",
            self.instance.version_id
        )
    }

    fn curse(&self, path: &str) -> Result<RequestBuilder> {
        self.curse_request(Method::GET, path)
    }

    fn curse_request(&self, method: Method, path: &str) -> Result<RequestBuilder> {
        Ok(self
            .client
            .request(method, format!("{CURSEFORGE}/{path}"))
            .header(
                "x-api-key",
                self.curse_key.as_ref().context("Нужен ключ CurseForge")?,
            ))
    }

    fn curse_filter(&self, request: RequestBuilder, kind: ContentKind) -> Result<RequestBuilder> {
        let mut request = request.query(&[("gameVersion", &self.instance.version_id)]);
        if kind == ContentKind::Mod {
            request = request.query(&[("modLoaderType", self.loader()?.curse_id())]);
        }
        Ok(request)
    }

    fn search(&self, kind: ContentKind, query: &str, offset: u32) -> Result<Vec<Project>> {
        match self.source {
            Source::Modrinth => {
                let mut facets = vec![
                    vec![format!("project_type:{}", kind.modrinth())],
                    vec![format!("versions:{}", self.instance.version_id)],
                ];
                if kind == ContentKind::Mod {
                    facets.push(vec![format!("categories:{}", self.loader()?.slug())]);
                    facets.push(vec![
                        "client_side:required".into(),
                        "client_side:optional".into(),
                    ]);
                }
                #[derive(Deserialize)]
                struct Hits {
                    hits: Vec<Hit>,
                }
                #[derive(Deserialize)]
                struct Hit {
                    project_id: String,
                    title: String,
                    description: String,
                }
                let result: Hits = json(
                    self.client
                        .get(format!("{MODRINTH}/search"))
                        .query(&[
                            ("query", query),
                            ("facets", &serde_json::to_string(&facets)?),
                        ])
                        .query(&[("offset", offset), ("limit", 20)]),
                )?;
                Ok(result
                    .hits
                    .into_iter()
                    .map(|h| Project {
                        id: h.project_id,
                        title: h.title,
                        description: h.description,
                    })
                    .collect())
            }
            Source::Curseforge => {
                let request = self
                    .curse("mods/search")?
                    .query(&[
                        ("gameId", 432),
                        ("classId", kind.class_id()),
                        ("sortField", 2), // CurseForge: Popularity
                        ("pageSize", 20),
                        ("index", offset),
                    ])
                    .query(&[("searchFilter", query), ("sortOrder", "desc")]);
                let result: CurseData<Vec<CurseProject>> = json(self.curse_filter(request, kind)?)?;
                Ok(result
                    .data
                    .into_iter()
                    .map(|p| Project {
                        id: p.id.to_string(),
                        title: p.name,
                        description: p.summary,
                    })
                    .collect())
            }
        }
    }

    fn modrinth_file(
        &self,
        project: Option<&str>,
        pin: Option<&str>,
        matches_file: impl Fn(&MrFile) -> bool,
    ) -> Result<Download> {
        let pinned: Option<MrVersion> = pin
            .map(|id| {
                json(
                    self.client
                        .get(format!("{MODRINTH}/version/{}", identifier(id)?)),
                )
            })
            .transpose()?;
        let id = identifier(
            project
                .or_else(|| pinned.as_ref().map(|v| v.project_id.as_str()))
                .context("У зависимости нет проекта")?,
        )?
        .to_owned();
        let details: MrProject = json(self.client.get(format!("{MODRINTH}/project/{id}")))?;
        let kind = details.client_kind()?;
        let loader = (kind == ContentKind::Mod)
            .then(|| self.loader())
            .transpose()?;
        let mut loaders: Vec<_> = loader.into_iter().map(LoaderKind::slug).collect();
        // A Quilt mod can depend on a file published with only the Fabric tag.
        if loader == Some(LoaderKind::Quilt) {
            loaders.push(LoaderKind::Fabric.slug());
        }
        let compatible = |v: &MrVersion| {
            v.project_id == details.id
                && v.game_versions.contains(&self.instance.version_id)
                && (loaders.is_empty() || v.loaders.iter().any(|s| loaders.contains(&s.as_str())))
                && v.files
                    .iter()
                    .any(|f| kind.status(&f.filename) == Some(true))
        };
        let version = if let Some(v) = pinned {
            ensure!(
                Some(v.id.as_str()) == pin && compatible(&v),
                "{}",
                self.unavailable(&format!("{id} · {}", v.id))
            );
            v
        } else {
            let mut request = self
                .client
                .get(format!("{MODRINTH}/project/{id}/version"))
                .query(&[(
                    "game_versions",
                    serde_json::to_string(&[&self.instance.version_id])?,
                )]);
            if !loaders.is_empty() {
                request = request.query(&[("loaders", serde_json::to_string(&loaders)?)]);
            }
            let versions: Vec<MrVersion> = json(request)?;
            versions
                .into_iter()
                .filter(compatible)
                .min_by_key(|v| {
                    let fallback = loader.is_some_and(|l| !v.loaders.iter().any(|s| s == l.slug()));
                    (fallback, v.version_type != "release")
                })
                .with_context(|| self.unavailable(&id))?
        };
        let file = version
            .files
            .into_iter()
            .filter(|f| kind.status(&f.filename) == Some(true))
            .filter(matches_file)
            .min_by_key(|f| !f.primary)
            .context("Версия не содержит подходящего JAR/ZIP")?;
        let mut required = Vec::new();
        let mut optional = Vec::new();
        let mut conflicts = Vec::new();
        for dependency in version.dependencies {
            let target = (dependency.project_id, dependency.version_id);
            match dependency.dependency_type.as_str() {
                "required" => required.push(target),
                "optional" => optional.push(target),
                "incompatible" => conflicts.push(target),
                _ => (),
            }
        }
        Ok(Download {
            source: Source::Modrinth,
            kind,
            project: details.id,
            date: version.date_published,
            version: version.id,
            name: file.filename,
            card: details.card,
            sha512: Some(file.hashes.sha512),
            artifact: Artifact {
                sha1: file.hashes.sha1,
                size: file.size,
                url: file.url,
            },
            required,
            optional,
            conflicts,
        })
    }

    fn curse_project(&self, project: &str) -> Result<(CurseProject, ContentKind)> {
        let id: u64 = project.parse().context("Некорректный ID CurseForge")?;
        let details: CurseData<CurseProject> = json(self.curse(&format!("mods/{id}"))?)?;
        let project = details.data;
        ensure!(
            project.id == id
                && project.game_id == 432
                && project.allow_mod_distribution != Some(false),
            "Проект недоступен для загрузки через сторонний лаунчер"
        );
        let kind = match project.class_id {
            6 => ContentKind::Mod,
            12 => ContentKind::Resourcepack,
            6552 => ContentKind::Shader,
            _ => bail!("Тип проекта CurseForge не поддерживается"),
        };
        Ok((project, kind))
    }

    fn curse_files(&self, id: u64, kind: ContentKind, offset: u32) -> Result<CurseFilePage> {
        self.curse_files_with_timeout(id, kind, offset, std::time::Duration::from_secs(120))
    }

    fn curse_files_with_timeout(
        &self,
        id: u64,
        kind: ContentKind,
        offset: u32,
        timeout: std::time::Duration,
    ) -> Result<CurseFilePage> {
        const MAX_INDEX: u32 = 10_000; // CurseForge limits index + pageSize.
        ensure!(offset < MAX_INDEX, "Смещение вне диапазона CurseForge");
        let page_size = 50.min(MAX_INDEX - offset);
        let page: CurseFileResponse = json(
            self.curse_filter(self.curse(&format!("mods/{id}/files"))?, kind)?
                .timeout(timeout)
                .query(&[("index", offset), ("pageSize", page_size)]),
        )?;
        ensure!(
            page.pagination.index == offset && page.data.len() <= page_size as usize,
            "CurseForge вернул другую страницу файлов"
        );
        let next = offset + page.data.len() as u32;
        let next_offset =
            (next > offset && u64::from(next) < page.pagination.total_count && next < MAX_INDEX)
                .then_some(next);
        let files = page
            .data
            .into_iter()
            .filter(|f| {
                f.is_available
                    && f.is_server_pack != Some(true)
                    && f.mod_id == id
                    && f.game_versions.contains(&self.instance.version_id)
                    && kind.status(&f.file_name) == Some(true)
            })
            .collect();
        Ok(CurseFilePage { files, next_offset })
    }

    fn curse_details(&self, id: u64, file: u64) -> Result<CurseFile> {
        let details: CurseData<CurseFile> = json(self.curse(&format!("mods/{id}/files/{file}"))?)?;
        ensure!(
            details.data.id == file && details.data.mod_id == id && details.data.is_available,
            "CurseForge вернул другой или недоступный файл"
        );
        Ok(details.data)
    }

    fn curse_file(&self, project: &str, pin: Option<&str>) -> Result<Download> {
        let pin = pin
            .map(str::parse::<u64>)
            .transpose()
            .context("Некорректный ID файла CurseForge")?;
        let (project, kind) = self.curse_project(project)?;
        let id = project.id;
        // Read the loader-filtered list for pins too: a file ID alone doesn't establish compatibility.
        let selected = select_curse_file(pin, |offset| self.curse_files(id, kind, offset))?
            .with_context(|| self.unavailable(&project.name))?;
        let mut file = self.curse_details(id, selected.id)?;
        let url = match file.download_url.take() {
            Some(url) if !url.is_empty() => url,
            _ => {
                json::<CurseData<String>>(
                    self.curse(&format!("mods/{id}/files/{}/download-url", file.id))?,
                )
                .context("CurseForge не разрешил загрузку этого файла")?
                .data
            }
        };
        file.into_download(kind, url, project.into_card())
    }

    fn file(&self, project: Option<&str>, pin: Option<&str>) -> Result<Download> {
        match self.source {
            Source::Modrinth => self.modrinth_file(project, pin, |_| true),
            Source::Curseforge => self.curse_file(project.context("Нет ID зависимости")?, pin),
        }
    }
}

struct CurseFilePage {
    files: Vec<CurseFile>,
    next_offset: Option<u32>,
}

fn select_curse_file(
    pin: Option<u64>,
    mut page_at: impl FnMut(u32) -> Result<CurseFilePage>,
) -> Result<Option<CurseFile>> {
    let mut fallback = None;
    let mut offset = 0;
    loop {
        let page = page_at(offset)?;
        for file in page.files {
            if pin.map_or(file.release_type == 1, |id| file.id == id) {
                return Ok(Some(file));
            }
            if pin.is_none() && fallback.is_none() {
                fallback = Some(file);
            }
        }
        let Some(next) = page.next_offset else {
            return Ok(fallback);
        };
        offset = next;
    }
}

impl CurseFile {
    fn into_download(self, kind: ContentKind, url: String, card: ProjectCard) -> Result<Download> {
        let sha1 = self
            .hashes
            .into_iter()
            .find(|h| h.algo == 1)
            .context("CurseForge не вернул SHA-1 файла")?
            .value;
        let mut required = Vec::new();
        let mut optional = Vec::new();
        let mut conflicts = Vec::new();
        for dep in self.dependencies {
            let target = (Some(dep.mod_id.to_string()), None);
            match dep.relation_type {
                3 => required.push(target),
                2 => optional.push(target),
                5 => conflicts.push(target),
                _ => (),
            }
        }
        Ok(Download {
            source: Source::Curseforge,
            kind,
            project: self.mod_id.to_string(),
            date: self.file_date,
            version: self.id.to_string(),
            name: self.file_name,
            card,
            sha512: None,
            artifact: Artifact {
                size: self.file_length,
                sha1,
                url,
            },
            required,
            optional,
            conflicts,
        })
    }
}

#[derive(Deserialize)]
struct MrProject {
    id: String,
    project_type: String,
    client_side: String,
    #[serde(flatten)]
    card: ProjectCard,
}
impl MrProject {
    fn client_kind(&self) -> Result<ContentKind> {
        match self.project_type.as_str() {
            "mod" if self.client_side == "unsupported" => bail!("Это серверный мод"),
            "mod" => Ok(ContentKind::Mod),
            "shader" => Ok(ContentKind::Shader),
            "resourcepack" => Ok(ContentKind::Resourcepack),
            _ => bail!("Тип проекта Modrinth не поддерживается"),
        }
    }
}

fn curse_key(lib: &Library) -> Result<reqwest::header::HeaderValue> {
    let mut key = reqwest::header::HeaderValue::from_str(&Service::Curseforge.value(lib)?)?;
    key.set_sensitive(true);
    Ok(key)
}
#[derive(Deserialize)]
struct MrVersion {
    id: String,
    #[serde(default)]
    date_published: String,
    #[serde(default)]
    version_number: String,
    project_id: String,
    version_type: String,
    game_versions: Vec<String>,
    loaders: Vec<String>,
    files: Vec<MrFile>,
    dependencies: Vec<MrDependency>,
}
#[derive(Deserialize)]
struct MrFile {
    filename: String,
    primary: bool,
    size: u64,
    url: String,
    hashes: MrHash,
}
#[derive(Deserialize)]
struct MrHash {
    sha1: String,
    sha512: String,
}
#[derive(Deserialize)]
struct MrDependency {
    dependency_type: String,
    project_id: Option<String>,
    version_id: Option<String>,
}
#[derive(Deserialize)]
struct CurseData<T> {
    data: T,
}
#[derive(Deserialize)]
struct CurseFileResponse {
    data: Vec<CurseFile>,
    pagination: CursePagination,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CursePagination {
    index: u32,
    total_count: u64,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CurseProject {
    id: u64,
    game_id: u64,
    class_id: u32,
    name: String,
    summary: String,
    logo: Option<CurseLogo>,
    allow_mod_distribution: Option<bool>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CurseLogo {
    thumbnail_url: Option<String>,
    url: Option<String>,
}
impl CurseProject {
    fn into_card(self) -> ProjectCard {
        ProjectCard {
            title: self.name,
            description: self.summary,
            icon_url: self.logo.and_then(|logo| {
                logo.thumbnail_url
                    .filter(|url| !url.is_empty())
                    .or(logo.url)
            }),
        }
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CurseFile {
    id: u64,
    #[serde(default)]
    file_date: String,
    mod_id: u64,
    #[serde(default)]
    display_name: String,
    file_name: String,
    file_length: u64,
    download_url: Option<String>,
    is_available: bool,
    is_server_pack: Option<bool>,
    release_type: u8,
    game_versions: Vec<String>,
    hashes: Vec<CurseHash>,
    #[serde(default)]
    dependencies: Vec<CurseDependency>,
}
#[derive(Deserialize)]
struct CurseHash {
    algo: u8,
    value: String,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CurseDependency {
    pub mod_id: u64,
    pub relation_type: u8,
}

#[derive(Clone)]
struct Download {
    date: String,
    source: Source,
    kind: ContentKind,
    project: String,
    version: String,
    name: String,
    card: ProjectCard,
    artifact: Artifact,
    sha512: Option<String>,
    required: Vec<(Option<String>, Option<String>)>,
    optional: Vec<(Option<String>, Option<String>)>,
    conflicts: Vec<(Option<String>, Option<String>)>,
}

impl Download {
    fn installed(&self, sha512: String) -> InstalledFile {
        self.installed_with_hold(sha512, false)
    }

    fn installed_with_hold(&self, sha512: String, hold: bool) -> InstalledFile {
        InstalledFile::Pinned {
            name: self.name.clone(),
            version: self.version.clone(),
            sha512,
            card: Some(self.card.clone()),
            hold,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CurseVersions {
    pub versions: Vec<CurseVersion>,
    pub next_offset: Option<u32>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CurseVersion {
    pub version_id: String,
    pub display_name: String,
    pub file_name: String,
    pub size: u64,
    pub release_type: u8,
    pub dependencies: Vec<CurseDependency>,
}

pub fn curseforge_versions(
    lib: &Library,
    id: Uuid,
    kind: ContentKind,
    project: &str,
    offset: u32,
) -> Result<CurseVersions> {
    curseforge_file_choices(lib, id, kind, project, Some(offset))
}

pub fn curseforge_file_choices(
    lib: &Library,
    id: Uuid,
    kind: ContentKind,
    project: &str,
    offset: Option<u32>,
) -> Result<CurseVersions> {
    let state = lib.state()?;
    let catalog = Catalog::new(lib, state.instance(id)?, Source::Curseforge)?;
    let (project, actual_kind) = catalog.curse_project(project)?;
    ensure!(
        actual_kind == kind,
        "Тип дополнения не совпадает с выбранной вкладкой"
    );
    let page = match offset {
        Some(offset) => catalog.curse_files(project.id, kind, offset)?,
        None => CurseFilePage {
            files: select_curse_file(None, |offset| catalog.curse_files(project.id, kind, offset))?
                // The list can omit dependencies. Show the same metadata used at install time.
                .map(|file| catalog.curse_details(project.id, file.id))
                .transpose()?
                .into_iter()
                .collect(),
            next_offset: None,
        },
    };
    Ok(CurseVersions {
        next_offset: page.next_offset,
        versions: page
            .files
            .into_iter()
            .map(|f| CurseVersion {
                version_id: f.id.to_string(),
                display_name: f.display_name,
                file_name: f.file_name,
                size: f.file_length,
                release_type: f.release_type,
                dependencies: f.dependencies,
            })
            .collect(),
    })
}

pub fn search(
    lib: &Library,
    id: Uuid,
    source: Source,
    kind: ContentKind,
    query: &str,
    offset: u32,
) -> Result<Vec<Project>> {
    ensure!(query.len() <= 512, "Слишком длинный поисковый запрос");
    let state = lib.state()?;
    Catalog::new(lib, state.instance(id)?, source)?.search(kind, query.trim(), offset)
}

pub fn install(
    lib: &Library,
    id: Uuid,
    source: Source,
    kind: ContentKind,
    project: &str,
) -> Result<InstallReport> {
    install_with_version(lib, id, source, kind, project, None)
}

pub fn install_with_version(
    lib: &Library,
    id: Uuid,
    source: Source,
    kind: ContentKind,
    project: &str,
    version: Option<&str>,
) -> Result<InstallReport> {
    install_draft(
        lib,
        id,
        &[DraftItem {
            source,
            kind,
            project_id: project.into(),
            version_id: version.map(str::to_owned),
            include_dependencies: false,
        }],
    )
}

// Installed files plus the required dependencies the catalog could not supply.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct InstallReport {
    pub installed: Vec<String>,
    pub skipped: Vec<String>,
}

pub fn install_draft(lib: &Library, id: Uuid, items: &[DraftItem]) -> Result<InstallReport> {
    install_draft_with_progress(lib, id, items, |_| {})
}

pub fn install_draft_with_progress(
    lib: &Library,
    id: Uuid,
    items: &[DraftItem],
    report: impl Fn(LaunchProgress),
) -> Result<InstallReport> {
    ensure!(!items.is_empty(), "Черновик пуст");
    let state = lib.state()?;
    let instance = state.instance(id)?;
    let game = lib.game_dir(id)?;
    let index = read_index(game.parent().context("Папка сборки не найдена")?)?;
    let mut by_source = BTreeMap::<_, Vec<_>>::new();
    for item in items {
        by_source.entry(item.source).or_default().push(item);
    }
    let mut skipped = Vec::new();
    let mut plans = Vec::new();
    for (source, items) in by_source {
        let catalog = Catalog::new(lib, instance, source)?;
        let (resolved, missing) = resolve_projects(
            items,
            &HashMap::new(),
            &mut HashMap::new(),
            |project_id, pin| {
                if let Some(project) = project_id
                    && let Some(InstalledFile::Pinned {
                        name,
                        version,
                        sha512,
                        ..
                    }) = index.get(&content_key(source, ContentKind::Mod, project))
                    && pin.is_none_or(|pin| pin == version)
                    && ContentKind::Mod.status(name) == Some(true)
                    && let Some(mods) = content_folder(lib, id, ContentKind::Mod, false)?
                    && regular_file(&mods.join(name))?
                {
                    return match source {
                        Source::Modrinth => catalog.modrinth_file(project_id, Some(version), |f| {
                            f.hashes.sha512.eq_ignore_ascii_case(sha512)
                        }),
                        Source::Curseforge => catalog.file(project_id, Some(version)),
                    };
                }
                catalog.file(project_id, pin)
            },
        )?;
        skipped.extend(missing);
        for file in &resolved {
            for (project, version) in &file.conflicts {
                if let Some(other) = resolved.iter().find(|other| {
                    other.project != file.project
                        && (project.is_some() || version.is_some())
                        && project.as_ref().is_none_or(|id| id == &other.project)
                        && version.as_ref().is_none_or(|id| id == &other.version)
                }) {
                    bail!("Несовместимые файлы: {} и {}", file.name, other.name);
                }
            }
        }
        plans.push((catalog, resolved));
    }
    let files = download_plans(lib, plans, report)?;
    let installed = publish(lib, id, &files)?;
    Ok(InstallReport { installed, skipped })
}

type CatalogFiles = HashMap<(Option<String>, Option<String>), Download>;

fn resolve_projects<'a>(
    items: impl IntoIterator<Item = &'a DraftItem>,
    fixed: &HashMap<String, String>,
    cache: &mut CatalogFiles,
    mut lookup: impl FnMut(Option<&str>, Option<&str>) -> Result<Download>,
) -> Result<(Vec<Download>, Vec<String>)> {
    let mut cached = |project: Option<&str>, pin: Option<&str>| {
        let key = (project.map(str::to_owned), pin.map(str::to_owned));
        if let Some(file) = cache.get(&key) {
            return Ok(file.clone());
        }
        let file = lookup(project, pin)?;
        cache.insert(key, file.clone());
        Ok::<_, anyhow::Error>(file)
    };
    let roots = items
        .into_iter()
        .map(|item| {
            let file = cached(
                Some(identifier(&item.project_id)?),
                item.version_id.as_deref(),
            )
            .with_context(|| match &item.version_id {
                Some(version) => format!("Проект {}, версия {version}", item.project_id),
                None => format!("Проект {}", item.project_id),
            })?;
            ensure!(
                file.kind == item.kind,
                "Тип дополнения не совпадает с выбранной вкладкой"
            );
            Ok((item, file))
        })
        .collect::<Result<Vec<_>>>()?;
    let explicit: HashSet<_> = roots
        .iter()
        .filter(|(item, _)| item.version_id.is_some())
        .map(|(_, file)| file.project.as_str())
        .collect();
    let mut preferred = HashMap::<String, String>::new();
    let mut tried = HashSet::new();
    loop {
        let mut choose = |project: Option<&str>, pin: Option<&str>| {
            let pin = pin.or_else(|| project.and_then(|id| preferred.get(id).map(String::as_str)));
            cached(project, pin)
        };
        let files = roots
            .iter()
            .map(|(item, default)| {
                let mut file =
                    if item.version_id.is_none() && preferred.contains_key(&default.project) {
                        choose(Some(&default.project), None)?
                    } else {
                        default.clone()
                    };
                if item.include_dependencies {
                    file.required.append(&mut file.optional);
                }
                Ok(file)
            })
            .collect::<Result<Vec<_>>>()?;
        let error = match resolve_with(files, fixed.clone(), choose) {
            Ok(resolved) => return Ok(resolved),
            Err(error) => error,
        };
        let Some(conflict) = error.downcast_ref::<DependencyConflict>() else {
            return Err(error);
        };
        // Rebuild with the required file, including that version's own dependencies.
        if fixed.contains_key(&conflict.project)
            || explicit.contains(conflict.project.as_str())
            || tried.len() >= roots.len().saturating_mul(128)
            || !tried.insert((conflict.project.clone(), conflict.required.clone()))
        {
            return Err(error);
        }
        preferred.insert(conflict.project.clone(), conflict.required.clone());
    }
}

#[derive(Debug)]
struct DependencyConflict {
    project: String,
    selected: String,
    required: String,
}

impl DependencyConflict {
    fn check(project: &str, selected: &str, required: &str) -> Result<()> {
        if selected != required {
            return Err(Self {
                project: project.to_owned(),
                selected: selected.to_owned(),
                required: required.to_owned(),
            }
            .into());
        }
        Ok(())
    }
}

impl std::fmt::Display for DependencyConflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Конфликт версий зависимости {}: нужна {}, выбрана {}",
            self.project, self.required, self.selected
        )
    }
}

impl std::error::Error for DependencyConflict {}

fn resolve_with(
    mut files: Vec<Download>,
    mut seen: HashMap<String, String>,
    mut lookup: impl FnMut(Option<&str>, Option<&str>) -> Result<Download>,
) -> Result<(Vec<Download>, Vec<String>)> {
    // Register every selected version before following even the first dependency.
    for file in &files {
        ensure!(
            seen.insert(file.project.clone(), file.version.clone())
                .is_none(),
            "Проект указан в черновике дважды"
        );
    }
    let limit = files.len().saturating_mul(128);
    let mut skipped = Vec::new();
    let mut index = 0;
    while index < files.len() {
        for (project, pin) in std::mem::take(&mut files[index].required) {
            if let Some(project) = project.as_deref()
                && let Some(existing) = seen.get(project)
            {
                if let Some(pin) = pin {
                    DependencyConflict::check(project, existing, &pin)
                        .with_context(|| format!("Зависимость для {}", files[index].name))?;
                }
                continue;
            }
            // A dependency without a compatible file must not cancel the whole download:
            // the rest of the draft still installs and the caller reports the missing name.
            let file = match lookup(project.as_deref(), pin.as_deref()) {
                Ok(file) => file,
                Err(_) => {
                    let name = match (project, pin) {
                        (Some(project), _) => project,
                        (None, Some(pin)) => pin,
                        (None, None) => files[index].name.clone(),
                    };
                    if !skipped.contains(&name) {
                        skipped.push(name);
                    }
                    continue;
                }
            };
            if let Some(existing) = seen.get(&file.project) {
                DependencyConflict::check(&file.project, existing, &file.version)
                    .with_context(|| format!("Зависимость для {}", files[index].name))?;
            } else {
                ensure!(files.len() < limit, "Слишком много зависимостей");
                seen.insert(file.project.clone(), file.version.clone());
                files.push(file);
            }
        }
        index += 1;
    }
    Ok((files, skipped))
}

fn download_plans(
    lib: &Library,
    plans: Vec<(Catalog<'_>, Vec<Download>)>,
    report: impl Fn(LaunchProgress),
) -> Result<Vec<(Download, PathBuf)>> {
    let mut files = Vec::new();
    let total = plans.iter().map(|(_, files)| files.len() as u64).sum();
    for (catalog, downloads) in plans {
        for file in downloads {
            let completed = files.len() as u64;
            let size = file.artifact.size;
            let emit = |bytes, completed| {
                let mut event = LaunchProgress::new("Загрузка дополнений", completed, total);
                event.file = Some(FileProgress {
                    name: file.name.clone(),
                    completed: bytes,
                    total: size,
                });
                report(event);
            };
            emit(0, completed);
            let mut last = 0;
            let cache = cache_artifact_with_progress(
                lib,
                &catalog.client,
                &file.artifact,
                cdn_hosts(catalog.source),
                |progress| {
                    let received = progress.received_bytes;
                    if received < size && received - last >= 256 * 1024 {
                        last = received;
                        emit(received, completed);
                    }
                },
            )?;
            emit(size, completed + 1);
            files.push((file, cache));
        }
    }
    Ok(files)
}

fn cache_content(lib: &Library, catalog: &Catalog<'_>, file: &Download) -> Result<PathBuf> {
    cache_artifact(
        lib,
        &catalog.client,
        &file.artifact,
        cdn_hosts(catalog.source),
    )
}

fn cdn_hosts(source: Source) -> &'static [&'static str] {
    match source {
        Source::Modrinth => &["cdn.modrinth.com"],
        Source::Curseforge => &[
            "edge.forgecdn.net",
            "media.forgecdn.net",
            "mediafilez.forgecdn.net",
        ],
    }
}

fn cache_artifact(
    lib: &Library,
    client: &Client,
    artifact: &Artifact,
    hosts: &[&str],
) -> Result<PathBuf> {
    cache_artifact_with_progress(lib, client, artifact, hosts, |_| {})
}

fn cache_artifact_with_progress(
    lib: &Library,
    client: &Client,
    artifact: &Artifact,
    hosts: &[&str],
    progress: impl FnMut(DownloadProgress),
) -> Result<PathBuf> {
    ensure!(
        is_sha1(&artifact.sha1) && artifact.size > 0 && artifact.size <= 4 * 1024 * 1024 * 1024,
        "Некорректный размер или хеш дополнения"
    );
    let url = allowed_url(&artifact.url, hosts)?;
    let cache = lib.root().join("cache/content").join(&artifact.sha1);
    fetch_verified(
        &cache,
        &artifact.sha1,
        Some(artifact.size),
        || {
            // ForgeCDN sometimes redirects from its edge host to the media host. No API key is sent.
            let mut response = client.get(url.clone()).send()?;
            for _ in 0..4 {
                if !response.status().is_redirection() {
                    break;
                }
                let next = response
                    .headers()
                    .get("location")
                    .context("Нет адреса перенаправления CDN")?
                    .to_str()?;
                let next = response.url().join(next)?;
                response = client.get(allowed_url(next.as_str(), hosts)?).send()?;
            }
            ensure!(
                response.status().is_success(),
                "CDN: HTTP {}",
                response.status()
            );
            Ok(response)
        },
        progress,
    )?;
    Ok(cache)
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum InstalledFile {
    Legacy(String),
    Pinned {
        name: String,
        version: String,
        sha512: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        card: Option<ProjectCard>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        hold: bool,
    },
}

impl InstalledFile {
    fn name(&self) -> &str {
        match self {
            Self::Legacy(name) | Self::Pinned { name, .. } => name,
        }
    }
}

type ContentIndex = BTreeMap<String, InstalledFile>;

fn read_index(folder: &Path) -> Result<ContentIndex> {
    let path = folder.join("content.json");
    if !path.try_exists()? {
        return Ok(BTreeMap::new());
    }
    Ok(serde_json::from_reader(File::open(path)?)?)
}

fn content_key(source: Source, kind: ContentKind, project: &str) -> String {
    format!("{source:?}:{}:{project}", kind.modrinth())
}

fn publish(lib: &Library, id: Uuid, files: &[(Download, PathBuf)]) -> Result<Vec<String>> {
    publish_changes(lib, id, files, &HashMap::new())
}

fn publish_changes(
    lib: &Library,
    id: Uuid,
    files: &[(Download, PathBuf)],
    changes: &HashMap<String, updates::Current>,
) -> Result<Vec<String>> {
    let (instance, _lock) = lib.lock_instance(id)?;
    let mut installed = read_index(&instance)?;
    let mut staged = Vec::new();
    let mut targets = HashMap::<PathBuf, (&str, u64, String)>::new();
    let mut names = Vec::new();
    let mut originals = Vec::new();
    for (file, cache) in files {
        ensure!(
            file.kind.status(&file.name) == Some(true),
            "Некорректное имя файла дополнения"
        );
        let folder =
            content_folder_in(lib, &instance, file.kind, true)?.context("Нет папки дополнений")?;
        let key = content_key(file.source, file.kind, &file.project);
        let change = changes.get(&key);
        let mut disabled = false;
        if let Some(old) = change {
            disabled = !file
                .kind
                .status(&old.file_name)
                .context("Некорректное имя дополнения")?;
            let path = folder.join(&old.file_name);
            ensure!(
                sharing::fingerprint(&path, io::sink(), sharing::MAX_FILE)?.1 == old.sha512,
                "{} изменён после проверки. Повторите поиск обновлений",
                old.file_name
            );
            originals.push((path, old.sha512.clone()));
        }
        if let Some(old) = installed.get(&key).map(InstalledFile::name)
            && old != file.name
            && change.is_none_or(|c| !old.eq_ignore_ascii_case(c.base_name()))
        {
            ensure!(
                file.kind.status(old) == Some(true),
                "Некорректная запись content.json"
            );
            ensure!(
                !regular_file(&folder.join(old))?
                    && !regular_file(&folder.join(format!("{old}.disabled")))?,
                "Сначала удалите предыдущую версию: {old}"
            );
        }
        let active = folder.join(&file.name);
        let inactive = folder.join(format!("{}.disabled", file.name));
        let (target, other) = if disabled {
            (inactive, active)
        } else {
            (active, inactive)
        };
        ensure!(
            !regular_file(&other)?,
            "В сборке уже есть другая копия {}",
            file.name
        );
        if change.is_some() {
            ensure!(
                !targets.contains_key(&target)
                    && (!regular_file(&target)?
                        || originals.last().is_some_and(|(path, _)| path == &target)),
                "Файл {} уже существует",
                file.name
            );
        }
        let sha512 = if let Some((hash, size, digest)) = targets.get(&target) {
            ensure!(
                file.artifact.sha1.eq_ignore_ascii_case(hash) && file.artifact.size == *size,
                "Два проекта содержат разные файлы с именем {}",
                file.name
            );
            digest.clone()
        } else {
            let digest = if change.is_none() && regular_file(&target)? {
                sharing::verified_copy(&target, io::sink(), &file.artifact)
                    .with_context(|| format!("В сборке уже есть другой файл {}", file.name))?
            } else {
                let mut tmp = tempfile::NamedTempFile::new_in(folder)?;
                let digest = sharing::verified_copy(cache, &mut tmp, &file.artifact)
                    .with_context(|| format!("Кэш повреждён: {}", file.name))?;
                tmp.as_file().sync_all()?;
                staged.push((tmp, target.clone(), digest.clone()));
                digest
            };
            targets.insert(
                target,
                (&file.artifact.sha1, file.artifact.size, digest.clone()),
            );
            names.push(file.name.clone());
            digest
        };
        ensure!(
            file.sha512
                .as_ref()
                .is_none_or(|expected| expected.eq_ignore_ascii_case(&sha512)),
            "SHA-512 файла {} не совпадает с каталогом",
            file.name
        );
        let hold =
            file.kind == ContentKind::Mod && change.is_some_and(|old| old.is_downgrade(&file.date));
        installed.insert(key, file.installed_with_hold(sha512, hold));
    }
    ensure!(
        originals.len() == changes.len(),
        "Список обновлений изменился"
    );
    transaction::publish(&instance, originals, staged, &installed)?;
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        catalog::CatalogEntry,
        loaders::{Loader, LoaderKind},
        mods,
    };
    use serde_json::json;
    use sha1::{Digest, Sha1};

    pub(super) fn instance(lib: &Library) -> Result<Uuid> {
        named_instance(lib, "Основная")
    }

    fn named_instance(lib: &Library, name: &str) -> Result<Uuid> {
        let entry: CatalogEntry = serde_json::from_value(
            json!({"id":"1.21.4","type":"release","releaseTime":"2024-12-03","url":"https://piston-meta.mojang.com/example","sha1":"0".repeat(40)}),
        )?;
        Ok(lib
            .add_with_loader(
                &entry,
                Some(name),
                Some(Loader {
                    kind: LoaderKind::Fabric,
                    version: "0.16.10".into(),
                }),
            )?
            .id)
    }

    #[test]
    fn curseforge_uses_the_file_sha1_and_only_required_dependencies() -> Result<()> {
        let project: CurseProject = serde_json::from_value(json!({
            "id":42, "gameId":432, "classId":6, "name":"Sample", "summary":"Short description",
            "logo":{"url":"https://media.forgecdn.net/avatars/sample.png"}
        }))?;
        let file: CurseData<CurseFile> = serde_json::from_value(json!({"data":{
            "id":87, "modId":42, "fileName":"sample.jar", "fileLength":3,
            "isAvailable":true, "releaseType":1, "gameVersions":["1.21.4","Fabric"], "downloadUrl":null,
            "hashes":[{"algo":2,"value":"unused-md5"},{"algo":1,"value":"a9993e364706816aba3e25717850c26c9cd0d89d"}],
            "dependencies":[{"modId":7,"relationType":3},{"modId":8,"relationType":2}]
        }}))?;
        let download = file.data.into_download(
            ContentKind::Mod,
            "https://edge.forgecdn.net/files/1/sample.jar".into(),
            project.into_card(),
        )?;
        assert_eq!(download.project, "42");
        assert_eq!(download.version, "87");
        assert_eq!(download.card.title, "Sample");
        assert_eq!(download.card.description, "Short description");
        assert_eq!(
            download.card.icon_url.as_deref(),
            Some("https://media.forgecdn.net/avatars/sample.png")
        );
        assert_eq!(download.required, [(Some("7".into()), None)]);
        assert_eq!(download.optional, [(Some("8".into()), None)]);
        assert_eq!(
            download.artifact.sha1,
            format!("{:x}", Sha1::digest(b"abc"))
        );
        Ok(())
    }

    #[test]
    fn installed_cards_list_disabled_catalog_mods_and_keep_legacy_and_local_files() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let lib = Library::open(temp.path())?;
        let id = instance(&lib)?;
        let folder = content_folder(&lib, id, ContentKind::Mod, true)?.unwrap();
        for name in [
            "fresh.jar.disabled",
            "legacy.jar",
            "local.jar",
            "pinned.jar",
        ] {
            fs::write(folder.join(name), b"mod")?;
        }
        let card = json!({"title":"Sample", "description":"Short description", "icon_url":"https://cdn.modrinth.com/sample.png"});
        let index = json!({
            "Modrinth:mod:new": {"name":"fresh.jar", "version":"v1", "sha512":"test", "card":card},
            "Modrinth:mod:old": "legacy.jar",
            "Curseforge:mod:42": {"name":"pinned.jar", "version":"v1", "sha512":"test"}
        });
        fs::write(
            folder
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .join("content.json"),
            serde_json::to_vec(&index)?,
        )?;

        let listed = serde_json::to_value(cards::list(&lib, id, ContentKind::Mod)?)?;
        assert_eq!(listed[0]["enabled"], false);
        assert_eq!(listed[0]["project"]["card"], card);
        assert_eq!(
            listed[1]["project"],
            json!({"source":"modrinth", "id":"old"})
        );
        assert_eq!(
            listed[2],
            json!({"fileName":"local.jar", "enabled":true, "skipUpdates":false})
        );
        assert_eq!(
            listed[3]["project"],
            json!({"source":"curseforge", "id":"42"})
        );
        Ok(())
    }

    #[test]
    fn curseforge_selects_a_compatible_pin_across_pages_without_substitution() -> Result<()> {
        let page = |offset| -> Result<CurseFilePage> {
            let (id, release_type, next_offset) = match offset {
                0 => (12, 2, Some(1)),
                1 => (11, 1, None),
                _ => panic!("unexpected page {offset}"),
            };
            let file = serde_json::from_value(
                json!({"id":id,"modId":42,"fileName":"sample.jar","fileLength":3,
                "isAvailable":true,"isServerPack":null,"releaseType":release_type,"gameVersions":["1.21.4","Fabric"],
                "hashes":[],"dependencies":[]}),
            )?;
            Ok(CurseFilePage {
                files: vec![file],
                next_offset,
            })
        };
        assert_eq!(select_curse_file(Some(12), page)?.unwrap().id, 12);
        assert_eq!(select_curse_file(Some(11), page)?.unwrap().id, 11);
        assert_eq!(select_curse_file(None, page)?.unwrap().id, 11);
        assert!(select_curse_file(Some(99), page)?.is_none());
        Ok(())
    }

    #[test]
    #[ignore = "uses the configured CurseForge key and downloads Fabric API to a temporary library"]
    fn curseforge_editor_catalog_and_download() -> Result<()> {
        let configured = Library::open_configured()?;
        let state = configured.state()?;
        let target = state
            .instances
            .iter()
            .find(|i| {
                i.loader
                    .as_ref()
                    .is_some_and(|l| l.kind == LoaderKind::Fabric)
            })
            .context("Нужна сборка Fabric")?;
        let query = serde_json::from_value(json!({
            "kind":"mod", "query":"Fabric API", "offset":0, "categories":[], "sort":"relevance"
        }))?;
        let page = packs::browse_curseforge(&configured, target.id, query)?;
        assert!(
            page["data"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["id"] == 306612)
        );
        let choices =
            curseforge_file_choices(&configured, target.id, ContentKind::Mod, "306612", None)?;
        let version = choices.versions.first().context("Нет версии Fabric API")?;
        let catalog = Catalog::new(&configured, target, Source::Curseforge)?;
        let file = catalog.curse_file("306612", None)?;
        assert_eq!(version.version_id, file.version);
        let temp = tempfile::tempdir()?;
        let lib = Library::open(temp.path())?;
        assert_eq!(
            cache_content(&lib, &catalog, &file)?.metadata()?.len(),
            version.size
        );
        Ok(())
    }

    #[test]
    #[ignore = "requires GMFN_CURSEFORGE_API_KEY and downloads a public CurseForge file"]
    fn curseforge_installs_the_selected_fabric_api_file() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let lib = Library::open(temp.path())?;
        let id = instance(&lib)?;
        let kind = ContentKind::Mod;
        let source = Source::Curseforge;
        let project = search(&lib, id, source, kind, "Fabric API", 0)?
            .into_iter()
            .find(|p| p.id == "306612")
            .context("Fabric API не найден")?;
        let version = curseforge_versions(&lib, id, kind, &project.id, 0)?
            .versions
            .into_iter()
            .next()
            .context("Нет файлов Fabric API для Minecraft 1.21.4")?;
        let item = DraftItem {
            source,
            kind,
            project_id: project.id.clone(),
            version_id: Some(version.version_id.clone()),
            include_dependencies: false,
        };
        let files = install_draft(&lib, id, &[item])?;
        assert!(files.installed.contains(&version.file_name));
        let installed = lib
            .game_dir(id)?
            .join(kind.folder())
            .join(&version.file_name);
        assert_eq!(installed.metadata()?.len(), version.size);
        assert_eq!(
            install_with_version(
                &lib,
                id,
                source,
                kind,
                &project.id,
                Some(&version.version_id)
            )?,
            files
        );
        println!(
            "CurseForge: {} · {} · {} байт",
            project.title, version.file_name, version.size
        );
        Ok(())
    }

    #[test]
    fn install_conflicts_never_overwrite_files_or_partially_install_dependencies() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let lib = Library::open(temp.path())?;
        let id = instance(&lib)?;
        let sibling = named_instance(&lib, "Другая")?;
        let cache = temp.path().join("cached");
        fs::write(&cache, b"abc")?;
        let item = |name: &str| {
            (
                Download {
                    date: String::new(),
                    source: Source::Modrinth,
                    kind: ContentKind::Mod,
                    project: name.into(),
                    version: "v1".into(),
                    name: name.into(),
                    card: ProjectCard::default(),
                    sha512: None,
                    artifact: Artifact {
                        size: 3,
                        sha1: format!("{:x}", Sha1::digest(b"abc")),
                        url: String::new(),
                    },
                    required: vec![],
                    optional: vec![],
                    conflicts: vec![],
                },
                cache.clone(),
            )
        };
        let folder = content_folder(&lib, id, ContentKind::Mod, true)?.unwrap();
        fs::write(folder.join("dep.jar"), b"own file")?;
        let mut files = [item("main.jar"), item("dep.jar")];
        files[1].0.source = Source::Curseforge;
        assert!(publish(&lib, id, &files).is_err());
        assert!(!folder.join("main.jar").exists());
        assert_eq!(fs::read(folder.join("dep.jar"))?, b"own file");
        fs::remove_file(folder.join("dep.jar"))?;
        fs::write(&cache, b"xyz")?;
        assert!(publish(&lib, id, &files).is_err());
        assert!(!folder.join("main.jar").exists());
        fs::write(&cache, b"abc")?;
        publish(&lib, id, &files)?;
        publish(&lib, id, &files)?;
        let index = read_index(folder.parent().unwrap().parent().unwrap())?;
        assert_eq!(index["Modrinth:mod:main.jar"].name(), "main.jar");
        assert_eq!(index["Curseforge:mod:dep.jar"].name(), "dep.jar");
        let mut mirror = item("main.jar");
        mirror.0.source = Source::Curseforge;
        mirror.0.project = "42".into();
        assert_eq!(
            publish(&lib, id, &[item("main.jar"), mirror])?,
            ["main.jar"]
        );
        mods::set_enabled(&lib, id, "main.jar", false)?;
        assert!(publish(&lib, id, &files).is_err());
        assert!(!folder.join("main.jar").exists());
        assert!(mods::remove_file(&lib, id, ContentKind::Mod, "../main.jar.disabled").is_err());
        mods::remove_file(&lib, id, ContentKind::Mod, "main.jar.disabled")?;
        assert_eq!(mods::list(&lib, id)?.len(), 1);
        assert!(mods::list(&lib, sibling)?.is_empty());
        Ok(())
    }

    #[test]
    #[ignore = "downloads public Modrinth files"]
    fn modrinth_draft_installs_required_dependencies_and_respects_selected_dependency_version()
    -> Result<()> {
        let temp = tempfile::tempdir()?;
        let lib = Library::open(temp.path())?;
        let id = instance(&lib)?;
        let item = |project: &str, version: &str| DraftItem {
            source: Source::Modrinth,
            kind: ContentKind::Mod,
            project_id: project.into(),
            version_id: Some(version.into()),
            include_dependencies: false,
        };
        let mut draft = vec![item("YL57xq9U", "Ca054sTe")]; // Iris 1.8.8 requires any compatible Sodium.
        draft.push(item("AANobbMI", "QuV9hMgB")); // Explicitly select 0.6.9 instead of the latest.
        draft[0].version_id = Some("LZrmMq4i".into()); // Iris 1.8.5 pins another Sodium version.
        assert!(install_draft(&lib, id, &draft).is_err());
        assert!(!lib.root().join("cache/content").exists());
        draft[0].version_id = Some("Ca054sTe".into());
        let auto = named_instance(&lib, "Автозависимости")?;
        assert!(
            install_draft(&lib, auto, &draft[..1])?
                .installed
                .iter()
                .any(|f| f.contains("sodium"))
        );
        draft.push(item("PtjYWJkn", "f4TfteNb")); // Sodium Extra also requires Sodium; Iris and Reese's are optional.
        let files = install_draft(&lib, id, &draft)?.installed;
        assert_eq!(files.len(), 3);
        assert!(
            files
                .iter()
                .any(|name| name.contains("sodium-fabric-0.6.9+"))
        );
        assert_eq!(mods::list(&lib, id)?.len(), 3);
        let game = lib.game_dir(id)?;
        let index = read_index(game.parent().unwrap())?;
        let InstalledFile::Pinned {
            card: Some(card), ..
        } = &index["Modrinth:mod:AANobbMI"]
        else {
            panic!("Sodium metadata was not saved");
        };
        assert_eq!(card.title, "Sodium");
        assert!(!card.description.is_empty());
        assert!(card.icon_url.is_some());
        let legacy = cards::projects(&lib, id, Source::Modrinth, &["AANobbMI".into()])?;
        assert_eq!(legacy["AANobbMI"].title, card.title);
        draft[2].include_dependencies = true;
        let files = install_draft(&lib, id, &draft[2..])?.installed;
        assert!(files.iter().any(|f| f.contains("reeses-sodium-options")));
        assert!(files.iter().any(|f| f.contains("sodium-fabric-0.6.9+")));
        assert_eq!(mods::list(&lib, id)?.len(), 4);
        Ok(())
    }

    #[test]
    #[ignore = "downloads public Modrinth files"]
    fn modrinth_uses_the_required_sodium_on_neoforge_and_quilt() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let lib = Library::open(temp.path())?;
        let entry = serde_json::from_value(json!({
            "id":"1.21.5", "type":"release", "releaseTime":"2025-03-25",
            "url":"https://piston-meta.mojang.com/example", "sha1":"0".repeat(40)
        }))?;
        let item = |project: &str, version: Option<&str>| DraftItem {
            source: Source::Modrinth,
            kind: ContentKind::Mod,
            project_id: project.into(),
            version_id: version.map(str::to_owned),
            include_dependencies: false,
        };
        for (kind, loader, iris, sodium) in [
            (LoaderKind::Neoforge, "21.5.101", "KAopiPos", "FbKAFCUM"),
            (LoaderKind::Quilt, "0.29.2", "U6evbjd0", "fVbw1C7i"),
        ] {
            let instance = lib.add_with_loader(
                &entry,
                Some(kind.slug()),
                Some(Loader {
                    kind,
                    version: loader.into(),
                }),
            )?;
            let mut items = Vec::new();
            if kind == LoaderKind::Neoforge {
                // The automatic pick is 0.6.13, but this Iris requires 0.6.12.
                items.push(item("AANobbMI", None));
            }
            items.push(item("YL57xq9U", Some(iris)));
            assert_eq!(install_draft(&lib, instance.id, &items)?.installed.len(), 2);
            let game = lib.game_dir(instance.id)?;
            let index = read_index(game.parent().unwrap())?;
            assert!(matches!(
                &index["Modrinth:mod:AANobbMI"],
                InstalledFile::Pinned { version, .. } if version == sodium
            ));
        }
        Ok(())
    }

    #[test]
    #[ignore = "downloads public Modrinth files"]
    fn modrinth_installs_mod_with_dependency_and_both_pack_kinds() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let lib = Library::open(temp.path())?;
        let id = instance(&lib)?;
        for (kind, project, query) in [
            (ContentKind::Mod, "iris", "Iris"),
            (ContentKind::Shader, "makeup-ultra-fast-shaders", "MakeUp"),
            (
                ContentKind::Resourcepack,
                "fast-better-grass",
                "Fast Better Grass",
            ),
        ] {
            assert!(!search(&lib, id, Source::Modrinth, kind, query, 0)?.is_empty());
            let files = install(&lib, id, Source::Modrinth, kind, project)?.installed;
            if kind == ContentKind::Mod {
                assert!(files.iter().any(|f| f.to_lowercase().contains("sodium")));
            }
            let name = &files[0];
            assert!(lib.game_dir(id)?.join(kind.folder()).join(name).is_file());
            let off = mods::toggle_file(&lib, id, kind, name, false)?;
            assert!(mods::toggle_file(&lib, id, kind, &off.file_name, true)?.enabled);
            mods::remove_file(&lib, id, kind, name)?;
            println!("{kind:?}: {}", files.join(", "));
        }
        Ok(())
    }
}
