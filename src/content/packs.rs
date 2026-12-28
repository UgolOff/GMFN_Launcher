use super::*;
use crate::catalog::Mojang;
use crate::loaders::{Loader, LoaderKind};
use crate::storage::relative;
use serde_json::Value;
use std::io::Read;
use zip::ZipArchive;

const MAX_FILE: u64 = 1 << 30;
const MAX_TOTAL: u64 = 16 << 30;
const MAX_ENTRIES: usize = 16_384;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowseQuery {
    kind: Option<ContentKind>, // None selects independent modpacks.
    query: String,
    offset: u32,
    sort: String,
    categories: Vec<u32>,
    game_version: Option<String>,
}

pub fn browse_curseforge(lib: &Library, id: Uuid, options: BrowseQuery) -> Result<Value> {
    ensure!(
        options.query.len() <= 512 && options.categories.len() <= 10 && options.offset < 10_000,
        "Недопустимые параметры поиска"
    );
    let state = lib.state()?;
    let cat = Catalog::new(lib, state.instance(id)?, Source::Curseforge)?;
    let sort = match options.sort.as_str() {
        "downloads" => 6,
        "updated" => 3,
        "newest" => 11,
        "name" => 4,
        _ => 2,
    };
    let mut request = cat
        .curse("mods/search")?
        .query(&[
            ("gameId", 432),
            ("classId", options.kind.map_or(4471, ContentKind::class_id)),
            ("pageSize", 20.min(10_000 - options.offset)),
            ("index", options.offset),
            ("sortField", sort),
        ])
        .query(&[
            ("searchFilter", options.query.as_str()),
            ("sortOrder", if sort == 4 { "asc" } else { "desc" }),
        ]);
    if !options.categories.is_empty() {
        request = request.query(&[("categoryIds", serde_json::to_string(&options.categories)?)]);
    }
    if let Some(kind) = options.kind {
        request = cat.curse_filter(request, kind)?;
    } else if let Some(version) = options.game_version {
        request = request.query(&[("gameVersion", identifier(&version)?)]);
    }
    json(request)
}

pub fn curse_pack_versions(
    lib: &Library,
    id: Uuid,
    project: u64,
    offset: u32,
    game_version: Option<&str>,
) -> Result<Value> {
    ensure!(offset < 10_000, "Смещение вне диапазона CurseForge");
    let state = lib.state()?;
    let cat = Catalog::new(lib, state.instance(id)?, Source::Curseforge)?;
    let mut request = cat
        .curse(&format!("mods/{project}/files"))?
        .query(&[("pageSize", 50.min(10_000 - offset)), ("index", offset)]);
    if let Some(version) = game_version {
        request = request.query(&[("gameVersion", identifier(version)?)]);
    }
    json(request)
}

pub fn curse_categories(lib: &Library, id: Uuid, kind: Option<ContentKind>) -> Result<Value> {
    let state = lib.state()?;
    let cat = Catalog::new(lib, state.instance(id)?, Source::Curseforge)?;
    json(cat.curse("categories")?.query(&[
        ("gameId", 432),
        ("classId", kind.map_or(4471, ContentKind::class_id)),
    ]))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CurseProjectPage {
    slug: String,
    description: String,
    screenshots: Vec<CurseScreenshot>,
}

#[derive(Deserialize, Serialize)]
struct CurseScreenshot {
    url: String,
    title: String,
    description: String,
}

pub fn curse_project_page(lib: &Library, id: Uuid, project: u64) -> Result<CurseProjectPage> {
    #[derive(Deserialize)]
    struct Metadata {
        slug: String,
        #[serde(default)]
        screenshots: Vec<CurseScreenshot>,
    }

    let state = lib.state()?;
    let cat = Catalog::new(lib, state.instance(id)?, Source::Curseforge)?;
    let info: CurseData<Metadata> = json(cat.curse(&format!("mods/{project}"))?)?;
    let description: CurseData<String> = json(cat.curse(&format!("mods/{project}/description"))?)?;
    Ok(CurseProjectPage {
        slug: info.data.slug,
        description: description.data,
        screenshots: info.data.screenshots,
    })
}

fn archive_artifact(cat: &Catalog<'_>, project: &str, version: &str) -> Result<Artifact> {
    match cat.source {
        Source::Modrinth => {
            #[derive(Deserialize)]
            struct ProjectType {
                project_type: String,
                id: String,
            }
            let item: ProjectType = json(
                cat.client
                    .get(format!("{MODRINTH}/project/{}", identifier(project)?)),
            )?;
            let release: MrVersion = json(
                cat.client
                    .get(format!("{MODRINTH}/version/{}", identifier(version)?)),
            )?;
            ensure!(
                item.project_type == "modpack"
                    && release.project_id == item.id
                    && release.id == version,
                "Это не версия выбранной сборки Modrinth"
            );
            let file = release
                .files
                .into_iter()
                .filter(|f| f.filename.ends_with(".mrpack"))
                .min_by_key(|f| !f.primary)
                .context("Нет файла .mrpack")?;
            Ok(Artifact {
                sha1: file.hashes.sha1,
                size: file.size,
                url: file.url,
            })
        }
        Source::Curseforge => {
            let (project, version) = (project.parse::<u64>()?, version.parse::<u64>()?);
            let info: CurseData<CurseProject> = json(cat.curse(&format!("mods/{project}"))?)?;
            ensure!(
                info.data.id == project
                    && info.data.game_id == 432
                    && info.data.class_id == 4471
                    && info.data.allow_mod_distribution != Some(false),
                "Сборка недоступна для стороннего лаунчера"
            );
            let file: CurseData<CurseFile> =
                json(cat.curse(&format!("mods/{project}/files/{version}"))?)?;
            let file = file.data;
            ensure!(
                file.mod_id == project
                    && file.id == version
                    && file.is_available
                    && file.is_server_pack != Some(true),
                "Недоступный файл сборки CurseForge"
            );
            let url = match file.download_url {
                Some(s) if !s.is_empty() => s,
                _ => {
                    json::<CurseData<String>>(
                        cat.curse(&format!("mods/{project}/files/{version}/download-url"))?,
                    )?
                    .data
                }
            };
            let hash = file
                .hashes
                .into_iter()
                .find(|h| h.algo == 1)
                .context("Нет SHA-1 архива")?;
            Ok(Artifact {
                sha1: hash.value,
                size: file.file_length,
                url,
            })
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MrPack {
    format_version: u32,
    game: String,
    name: String,
    dependencies: BTreeMap<String, String>,
    files: Vec<MrEntry>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MrEntry {
    path: String,
    file_size: u64,
    hashes: MrHash,
    downloads: Vec<String>,
    #[serde(default)]
    env: HashMap<String, String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CfPack {
    manifest_type: String,
    manifest_version: u32,
    name: String,
    minecraft: CfMinecraft,
    files: Vec<CfEntry>,
    overrides: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CfMinecraft {
    version: String,
    mod_loaders: Vec<CfLoader>,
}
#[derive(Deserialize)]
struct CfLoader {
    id: String,
    primary: bool,
}
#[derive(Deserialize)]
struct CfEntry {
    #[serde(rename = "projectID")]
    project: u64,
    #[serde(rename = "fileID")]
    file: u64,
    required: bool,
}

fn loader(kind: &str, version: &str) -> Result<Loader> {
    let kind = match kind {
        "fabric" | "fabric-loader" => LoaderKind::Fabric,
        "quilt" | "quilt-loader" => LoaderKind::Quilt,
        "forge" => LoaderKind::Forge,
        "neoforge" => LoaderKind::Neoforge,
        _ => bail!("Неизвестный загрузчик: {kind}"),
    };
    Ok(Loader {
        kind,
        version: identifier(version)?.to_owned(),
    })
}

pub(super) fn pack_path(name: &str) -> Result<&Path> {
    let path = relative(name)?;
    for part in name.split('/') {
        let stem = part
            .split('.')
            .next()
            .unwrap_or("")
            .trim_end()
            .to_ascii_uppercase();
        ensure!(
            !part.ends_with(['.', ' '])
                && !part.contains(['<', '>', '"', '|', '?', '*'])
                && !part.chars().any(char::is_control)
                && !matches!(
                    stem.as_str(),
                    "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
                )
                && !stem
                    .strip_prefix("COM")
                    .or_else(|| stem.strip_prefix("LPT"))
                    .is_some_and(|n| matches!(
                        n,
                        "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                    )),
            "Недопустимое имя в сборке: {name}"
        );
    }
    Ok(path)
}

fn reserve(total: &mut u64, size: u64) -> Result<()> {
    ensure!(
        size <= MAX_FILE && size <= MAX_TOTAL - *total,
        "Сборка превышает допустимый размер"
    );
    *total += size;
    Ok(())
}

fn overrides(zip: &mut ZipArchive<File>, prefix: &str, game: &Path, total: &mut u64) -> Result<()> {
    pack_path(prefix)?;
    let prefix = format!("{prefix}/");
    for i in 0..zip.len() {
        let entry = zip.by_index(i)?;
        let Some(name) = entry.name().strip_prefix(&prefix) else {
            continue;
        };
        if entry.is_dir() {
            continue;
        }
        ensure!(
            entry.is_file() && !entry.is_symlink(),
            "Ссылка в архиве сборки"
        );
        let target = game.join(pack_path(name)?);
        let size = entry.size();
        reserve(total, size)?;
        fs::create_dir_all(target.parent().context("Некорректный путь в архиве")?)?;
        // All writes are confined to this new instance's staging directory. Client overrides take precedence.
        ensure!(
            io::copy(&mut entry.take(size + 1), &mut File::create(target)?)? == size,
            "Размер файла архива не совпадает"
        );
    }
    Ok(())
}

pub fn install(
    lib: &Library,
    id: Uuid,
    source: Source,
    project: &str,
    version: &str,
) -> Result<Instance> {
    let state = lib.state()?;
    let cat = Catalog::new(lib, state.instance(id)?, source)?;
    let artifact = archive_artifact(&cat, project, version)?;
    ensure!(artifact.size <= 512 << 20, "Архив сборки превышает 512 МиБ");
    let path = cache_artifact(lib, &cat.client, &artifact, cdn_hosts(source))?;
    let mut zip = ZipArchive::new(File::open(path)?)?;
    ensure!(zip.len() <= MAX_ENTRIES, "Слишком много файлов в архиве");
    let mut total = 0;
    let mojang = Mojang::new(lib.root())?;
    let origin = crate::library::PackOrigin {
        source,
        project: project.to_owned(),
        version: version.to_owned(),
    };
    match source {
        Source::Modrinth => {
            let mut pack: MrPack = serde_json::from_slice(&remote::bytes(
                zip.by_name("modrinth.index.json")?,
                8 << 20,
            )?)?;
            ensure!(
                pack.format_version == 1
                    && pack.game == "minecraft"
                    && pack.dependencies.len() <= 2
                    && pack.files.len() <= MAX_ENTRIES,
                "Формат сборки Modrinth не поддерживается"
            );
            let mc = pack
                .dependencies
                .remove("minecraft")
                .context("Не указана версия Minecraft")?;
            let entry = mojang.entry(&mc)?;
            let loader = pack
                .dependencies
                .into_iter()
                .next()
                .map(|(k, v)| loader(&k, &v))
                .transpose()?;
            if let Some(l) = &loader {
                l.verify_pin(&mc)?;
            }
            lib.add_prepared(&entry, &pack.name, loader, true, |instance, folder| {
                instance.catalog_pack = Some(origin);
                let mut index = ContentIndex::new();
                let game = folder.join("game");
                let catalog = Catalog::new(lib, instance, source)?;
                for file in pack.files {
                    if file.env.get("client").is_some_and(|s| s == "unsupported") {
                        continue;
                    }
                    let relative = pack_path(&file.path)?;
                    reserve(&mut total, file.file_size)?;
                    let hosts = [
                        "cdn.modrinth.com",
                        "github.com",
                        "raw.githubusercontent.com",
                        "objects.githubusercontent.com",
                        "release-assets.githubusercontent.com",
                        "gitlab.com",
                    ];
                    let url = file
                        .downloads
                        .iter()
                        .find_map(|s| allowed_url(s, &hosts).ok())
                        .with_context(|| {
                            format!("Нет поддерживаемого источника для {}", file.path)
                        })?;
                    let artifact = Artifact {
                        size: file.file_size,
                        sha1: file.hashes.sha1,
                        url: url.to_string(),
                    };
                    let cache = cache_artifact(lib, &cat.client, &artifact, &hosts)?;
                    let target = game.join(relative);
                    fs::create_dir_all(target.parent().unwrap())?;
                    let digest =
                        sharing::verified_copy(&cache, File::create_new(&target)?, &artifact)?;
                    ensure!(
                        digest.eq_ignore_ascii_case(&file.hashes.sha512),
                        "Не совпал SHA-512: {}",
                        file.path
                    );
                    // Only independently verified catalog files earn a pin; overrides and other JARs still require review.
                    let segments: Vec<_> = url.path_segments().into_iter().flatten().collect();
                    if url.host_str() == Some("cdn.modrinth.com")
                        && let ["data", project, "versions", pin, _] = segments.as_slice()
                        && let Some((dir, name)) = file.path.split_once('/')
                        && ["mods", "shaderpacks", "resourcepacks"].contains(&dir)
                        && let Ok(download) =
                            catalog.modrinth_file(Some(project), Some(pin), |file| {
                                file.hashes.sha512.eq_ignore_ascii_case(&digest)
                            })
                        && dir == download.kind.folder()
                        && name == download.name
                        && download.artifact.size == file.file_size
                    {
                        index.insert(
                            content_key(source, download.kind, project),
                            download.installed(digest),
                        );
                    }
                }
                overrides(&mut zip, "overrides", &game, &mut total)?;
                overrides(&mut zip, "client-overrides", &game, &mut total)?;
                serde_json::to_writer(File::create_new(folder.join("content.json"))?, &index)?;
                Ok(())
            })
        }
        Source::Curseforge => {
            let pack: CfPack =
                serde_json::from_slice(&remote::bytes(zip.by_name("manifest.json")?, 8 << 20)?)?;
            ensure!(
                pack.manifest_version == 1
                    && pack.manifest_type == "minecraftModpack"
                    && pack.files.len() <= MAX_ENTRIES,
                "Формат сборки CurseForge не поддерживается"
            );
            let mc = pack.minecraft.version;
            let entry = mojang.entry(&mc)?;
            let loader = pack
                .minecraft
                .mod_loaders
                .iter()
                .find(|l| l.primary)
                .or(pack.minecraft.mod_loaders.first())
                .map(|l| {
                    let (kind, version) =
                        l.id.split_once('-')
                            .context("Неизвестный формат загрузчика CurseForge")?;
                    loader(kind, version)
                })
                .transpose()?;
            if let Some(l) = &loader {
                l.verify_pin(&mc)?;
            }
            lib.add_prepared(&entry, &pack.name, loader, true, |instance, folder| {
                instance.catalog_pack = Some(origin);
                let catalog = Catalog::new(lib, instance, source)?;
                let game = folder.join("game");
                let mut index = ContentIndex::new();
                for file in pack.files.into_iter().filter(|f| f.required) {
                    let download = catalog
                        .curse_file(&file.project.to_string(), Some(&file.file.to_string()))?;
                    reserve(&mut total, download.artifact.size)?;
                    let cache = cache_content(lib, &catalog, &download)?;
                    let dir = game.join(download.kind.folder());
                    fs::create_dir_all(&dir)?;
                    let digest = sharing::verified_copy(
                        &cache,
                        File::create_new(dir.join(pack_path(&download.name)?))?,
                        &download.artifact,
                    )?;
                    index.insert(
                        content_key(source, download.kind, &download.project),
                        download.installed(digest),
                    );
                }
                overrides(&mut zip, &pack.overrides, &game, &mut total)?;
                serde_json::to_writer(File::create_new(folder.join("content.json"))?, &index)?;
                Ok(())
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn archive_paths_stay_inside_the_game_on_windows_and_unix() {
        for name in [
            "../library.json",
            "/tmp/x",
            "mods\\file",
            "config/aux.yml",
            "a/.. /x",
            "c:x",
            "file:stream",
            "COM¹.txt",
        ] {
            assert!(pack_path(name).is_err(), "{name}");
        }
        assert!(pack_path("config/client settings.ini").is_ok());
    }

    #[test]
    #[ignore = "uses official loader metadata and downloads public Modrinth files"]
    fn installs_a_fabric_mod_and_modpack_for_unobfuscated_minecraft() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let lib = Library::open(temp.path())?;
        let mc = "26.1.2";
        let entry = Mojang::new(lib.root())?.entry(mc)?;
        let loader = crate::loaders::resolve(LoaderKind::Fabric, mc)?;
        let instance = lib.add_with_loader(&entry, None, Some(loader))?;

        let names = crate::content::install(
            &lib,
            instance.id,
            Source::Modrinth,
            ContentKind::Mod,
            "AANobbMI",
        )?
        .installed;
        let mods_dir = lib.game_dir(instance.id)?.join("mods");
        assert!(
            names
                .iter()
                .any(|name| name.starts_with("sodium-fabric-") && mods_dir.join(name).is_file())
        );

        // Remarkably Optimized pins a specific Fabric version instead of choosing the latest.
        let pack = install(&lib, instance.id, Source::Modrinth, "MNW3LUwK", "GhYqvzDF")?;
        assert_ne!(pack.id, instance.id);
        assert_eq!(pack.version_id, mc);
        let loader = pack.loader.context("Expected a Fabric modpack")?;
        assert_eq!(loader.kind, LoaderKind::Fabric);
        assert_eq!(loader.version, "0.19.5");
        assert!(!crate::mods::list(&lib, pack.id)?.is_empty());
        Ok(())
    }
}
