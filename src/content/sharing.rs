//! A share link contains a bounded manifest. Download URLs and Java arguments never come from it.
use super::*;
use crate::catalog::Mojang;
use crate::loaders::Loader;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use flate2::{Decompress, FlushDecompress, Status};
use sha2::{Digest, Sha512};
use std::collections::{BTreeSet, HashSet};
use std::io::{Read, Write};

mod compact;
mod ids;
mod local;
#[cfg(test)]
mod tests;
mod trust;
pub(crate) use trust::check_before_launch;
pub use trust::{ModReview, review_mods, trust_mod};

pub const PREFIX: &str = "gmfn://p/";
const V1_PREFIX: &str = "gmfn://pack/v1/";
pub const MAX_LINK: usize = 256 * 1024;
const MAX_JSON: usize = 512 * 1024;
const MAX_FILES: usize = 512;
pub(super) const MAX_FILE: u64 = 4 << 30;
const KINDS: [ContentKind; 3] = [
    ContentKind::Mod,
    ContentKind::Resourcepack,
    ContentKind::Shader,
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pin {
    pub(super) source: Source,
    pub(super) project: String,
    version: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
enum FileHash {
    #[serde(rename = "sha512")]
    Full(String),
    #[serde(rename = "sha512Prefix", skip_deserializing)]
    Prefix(String),
    #[serde(skip)]
    Catalog,
}

impl FileHash {
    fn selector(&self) -> &str {
        match self {
            Self::Full(hex) | Self::Prefix(hex) => hex,
            Self::Catalog => "",
        }
    }

    fn is_catalog(&self) -> bool {
        matches!(self, Self::Catalog)
    }

    fn matches(&self, digest: &str) -> bool {
        digest.len() == 128
            && digest
                .get(..self.selector().len())
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(self.selector()))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SharedFile {
    kind: ContentKind,
    name: String,
    size: u64,
    #[serde(flatten, skip_serializing_if = "FileHash::is_catalog")]
    hash: FileHash,
    #[serde(skip_serializing_if = "Option::is_none")]
    pin: Option<Pin>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pack {
    name: String,
    minecraft: String,
    loader: Option<Loader>,
    files: Vec<SharedFile>,
    #[serde(
        rename = "filesHash",
        skip_deserializing,
        skip_serializing_if = "Option::is_none"
    )]
    files_hash: Option<String>,
}

impl Pack {
    pub fn needs_local_files(&self) -> bool {
        self.files.iter().any(|file| file.pin.is_none())
    }

    fn validate(&self) -> Result<()> {
        crate::library::checked_name(&self.name)?;
        let bidi = |c: char| matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
        ensure!(
            !self.name.contains(bidi),
            "Недопустимое направление текста в названии сборки"
        );
        ensure!(
            !self.minecraft.is_empty()
                && self.minecraft.len() <= 180
                && self
                    .minecraft
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b" -_.+".contains(&c)),
            "Некорректная версия Minecraft"
        );
        if let Some(loader) = &self.loader {
            identifier(&loader.version)?;
        }
        ensure!(
            self.files.len() <= MAX_FILES,
            "В ссылке больше {MAX_FILES} дополнений"
        );
        if let Some(hash) = &self.files_hash {
            ensure!(
                !self.files.is_empty()
                    && hash.len() == 43
                    && URL_SAFE_NO_PAD
                        .decode(hash)
                        .is_ok_and(|bytes| bytes.len() == 32),
                "Некорректная контрольная сумма сборки"
            );
        }
        let mut names = HashSet::new();
        let mut projects = HashSet::new();
        let mut bytes = 0;
        for file in &self.files {
            ensure!(
                file.name.len() <= 255
                    && file.kind.status(&file.name) == Some(true)
                    && !file.name.contains(bidi),
                "Недопустимое имя дополнения"
            );
            ensure!(
                names.insert((file.kind.folder(), file.name.to_lowercase())),
                "Дважды указан файл {}",
                file.name
            );
            ensure!(
                file.size > 0
                    && file.size <= MAX_FILE
                    && match &file.hash {
                        FileHash::Full(hex) => hex.len() == 128,
                        FileHash::Prefix(hex) =>
                            self.files_hash.is_some() && hex.len() == compact::HINT_LEN,
                        FileHash::Catalog => self.files_hash.is_some() && file.pin.is_some(),
                    }
                    && file
                        .hash
                        .selector()
                        .bytes()
                        .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
                "Некорректный размер или SHA-512: {}",
                file.name
            );
            ensure!(
                file.kind != ContentKind::Mod || self.loader.is_some(),
                "Для модов нужен загрузчик"
            );
            bytes += file.size;
            if let Some(pin) = &file.pin {
                identifier(&pin.project)?;
                identifier(&pin.version)?;
                ensure!(
                    projects.insert(content_key(pin.source, file.kind, &pin.project)),
                    "Проект {} указан дважды",
                    pin.project
                );
            }
        }
        ensure!(
            bytes <= 16 << 30,
            "Общий размер дополнений превышает 16 ГиБ"
        );
        Ok(())
    }

    fn link(self, selectors: Option<&HashMap<String, String>>) -> Result<String> {
        self.validate()?;
        let link = format!(
            "{PREFIX}{}",
            URL_SAFE_NO_PAD.encode(compact::encode(self, selectors)?)
        );
        ensure!(link.len() <= MAX_LINK, "Ссылка слишком велика");
        Ok(link)
    }
}

pub fn preview(link: &str) -> Result<Pack> {
    read_link(link, None)
}

pub fn preview_in(lib: &Library, link: &str) -> Result<Pack> {
    read_link(link, Some(lib))
}

fn read_link(link: &str, lib: Option<&Library>) -> Result<Pack> {
    ensure!(link.len() <= MAX_LINK, "Ссылка слишком велика");
    let link = link.trim();
    let (payload, compact) = if let Some(payload) = link.strip_prefix(PREFIX) {
        (payload, true)
    } else {
        (
            link.strip_prefix(V1_PREFIX)
                .context("Ожидалась ссылка GMFN на сборку")?,
            false,
        )
    };
    let compressed = URL_SAFE_NO_PAD
        .decode(payload)
        .context("Повреждённая ссылка GMFN")?;
    let mut decoder = Decompress::new(true);
    let mut bytes = Vec::with_capacity(MAX_JSON + 1);
    let status = decoder.decompress_vec(&compressed, &mut bytes, FlushDecompress::Finish)?;
    ensure!(
        status == Status::StreamEnd
            && decoder.total_in() == compressed.len() as u64
            && bytes.len() <= MAX_JSON,
        "Манифест повреждён или слишком велик"
    );
    if compact && bytes.first() == Some(&ids::TAG) {
        let manifest: ids::Manifest =
            serde_json::from_slice(&bytes[1..]).context("Некорректный манифест сборки")?;
        return manifest.resolve(|mr, cf| ids::catalog_files(lib, mr, cf));
    }
    let pack: Pack = if compact {
        compact::decode(&bytes)
    } else {
        serde_json::from_slice(&bytes).map_err(Into::into)
    }
    .context("Некорректный манифест сборки")?;
    pack.validate()?;
    Ok(pack)
}

struct HashWriter<W> {
    output: W,
    hash: Sha512,
}
impl<W: Write> Write for HashWriter<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let count = self.output.write(bytes)?;
        self.hash.update(&bytes[..count]);
        Ok(count)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.output.flush()
    }
}

pub(super) fn verified_copy(
    path: &Path,
    output: impl Write,
    artifact: &Artifact,
) -> Result<String> {
    let mut writer = HashWriter {
        output,
        hash: Sha512::new(),
    };
    let (size, hash) = copy_and_hash(File::open(path)?, &mut writer, artifact.size, |_| {})?;
    ensure!(
        size == artifact.size && hash.eq_ignore_ascii_case(&artifact.sha1),
        "Размер или SHA-1 отличается от каталога"
    );
    Ok(format!("{:x}", writer.hash.finalize()))
}

pub(super) fn fingerprint(path: &Path, output: impl Write, limit: u64) -> Result<(u64, String)> {
    ensure!(regular_file(path)?, "Файл дополнения не найден");
    fingerprint_reader(File::open(path)?, output, limit)
}

fn fingerprint_reader(input: impl Read, output: impl Write, limit: u64) -> Result<(u64, String)> {
    let mut writer = HashWriter {
        output,
        hash: Sha512::new(),
    };
    let count = io::copy(&mut input.take(limit + 1), &mut writer)?;
    ensure!(count <= limit, "Размер файла превышает ожидаемый");
    Ok((count, format!("{:x}", writer.hash.finalize())))
}

pub(super) enum Origin {
    Catalog(String, Pin),
    Changed,
    Local,
}

pub(super) fn recorded(
    index: &ContentIndex,
    kind: ContentKind,
    name: &str,
    digest: &str,
) -> Origin {
    let mut result = Origin::Local;
    for source in [Source::Modrinth, Source::Curseforge] {
        let prefix = content_key(source, kind, "");
        for (key, file) in index {
            if let InstalledFile::Pinned {
                name: original,
                sha512,
                version,
                ..
            } = file
                && let Some(project) = key.strip_prefix(&prefix)
            {
                if sha512 == digest {
                    let known = Origin::Catalog(
                        original.clone(),
                        Pin {
                            source,
                            project: project.to_owned(),
                            version: version.clone(),
                        },
                    );
                    if original.eq_ignore_ascii_case(name) {
                        return known;
                    }
                    if matches!(result, Origin::Local) {
                        result = known;
                    }
                } else if original.eq_ignore_ascii_case(name) {
                    result = Origin::Changed;
                }
            }
        }
    }
    result
}

// Old indexes contain filenames only. Recover provenance from a catalog checksum, never from a filename alone.
fn identify(
    lib: &Library,
    instance: &Instance,
    index: &ContentIndex,
    entry: &SharedFile,
    path: &Path,
) -> Result<Origin> {
    let catalog = Catalog::new(lib, instance, Source::Modrinth)?;
    let response = catalog
        .client
        .get(format!("{MODRINTH}/version_file/{}", entry.hash.selector()))
        .query(&[("algorithm", "sha512")])
        .send()?;
    if response.status().is_success() {
        let version: MrVersion = serde_json::from_slice(&remote::bytes(response, 8 << 20)?)?;
        let selected =
            catalog.modrinth_file(Some(&version.project_id), Some(&version.id), |file| {
                entry.hash.matches(&file.hashes.sha512)
            })?;
        if selected.kind == entry.kind && selected.artifact.size == entry.size {
            return Ok(Origin::Catalog(
                selected.name,
                Pin {
                    source: Source::Modrinth,
                    project: selected.project,
                    version: selected.version,
                },
            ));
        }
    }
    identify_curse(lib, instance, index, entry, path)
}

fn identify_curse(
    lib: &Library,
    instance: &Instance,
    index: &ContentIndex,
    entry: &SharedFile,
    path: &Path,
) -> Result<Origin> {
    let prefix = content_key(Source::Curseforge, entry.kind, "");
    for (key, stored) in index {
        if stored.name() != entry.name {
            continue;
        }
        let Some(project) = key.strip_prefix(&prefix) else {
            continue;
        };
        let catalog = Catalog::new(lib, instance, Source::Curseforge)?;
        let (project, kind) = catalog.curse_project(project)?;
        if kind != entry.kind {
            continue;
        }
        let (_, sha1) = copy_and_hash(File::open(path)?, io::sink(), entry.size, |_| {})?;
        let mut offset = 0;
        loop {
            let page = catalog.curse_files(project.id, kind, offset)?;
            if let Some(file) = page.files.into_iter().find(|f| {
                f.file_name == entry.name
                    && f.file_length == entry.size
                    && f.hashes
                        .iter()
                        .any(|h| h.algo == 1 && h.value.eq_ignore_ascii_case(&sha1))
            }) {
                return Ok(Origin::Catalog(
                    file.file_name,
                    Pin {
                        source: Source::Curseforge,
                        project: project.id.to_string(),
                        version: file.id.to_string(),
                    },
                ));
            }
            let Some(next) = page.next_offset else { break };
            offset = next;
        }
    }
    Ok(Origin::Local)
}

pub fn export(lib: &Library, id: Uuid) -> Result<String> {
    Ok(export_with_archive(lib, id, || None)?.link)
}

#[derive(Serialize)]
pub struct SharedPack {
    pub link: String,
    pub pack: Pack,
    pub archive: Option<PathBuf>,
}

pub fn export_with_archive(
    lib: &Library,
    id: Uuid,
    choose_zip: impl FnOnce() -> Option<PathBuf>,
) -> Result<SharedPack> {
    let (folder, _lock) = lib.lock_instance(id)?;
    let state = lib.state()?;
    let instance = state.instance(id)?;
    let index = read_index(&folder)?;
    let mut files = Vec::new();
    let mut pending = Vec::new();
    for kind in KINDS {
        if kind == ContentKind::Mod && instance.loader.is_none() {
            continue;
        }
        for (name, path) in trust::active_files(lib, id, kind)? {
            ensure!(files.len() < MAX_FILES, "Слишком много дополнений");
            let (size, sha512) = fingerprint(&path, io::sink(), MAX_FILE)?;
            let mut entry = SharedFile {
                kind,
                name,
                size,
                hash: FileHash::Full(sha512),
                pin: None,
            };
            match recorded(&index, kind, &entry.name, entry.hash.selector()) {
                Origin::Catalog(name, pin) => {
                    entry.name = name;
                    entry.pin = Some(pin);
                }
                Origin::Changed => ensure!(
                    kind == ContentKind::Mod
                        && trust::trusted(&folder)?.contains(entry.hash.selector()),
                    "Изменён установленный файл {}. Восстановите его из каталога или явно подтвердите локальный мод перед обменом.",
                    entry.name
                ),
                Origin::Local => pending.push((files.len(), path)),
            }
            files.push(entry);
        }
    }
    let selectors = ids::recognize(instance, &mut files, &pending);
    for (i, path) in pending {
        let file = &mut files[i];
        if file.pin.is_none()
            && let Ok(Origin::Catalog(name, pin)) =
                identify_curse(lib, instance, &index, file, &path)
        {
            file.name = name;
            file.pin = Some(pin);
        }
    }
    let pack = Pack {
        name: instance.name.clone(),
        minecraft: instance.version_id.clone(),
        loader: instance.loader.clone(),
        files,
        files_hash: None,
    };
    let link = pack.clone().link(selectors.as_ref())?;
    let archive = if pack.needs_local_files() {
        choose_zip()
    } else {
        None
    };
    if let Some(path) = &archive {
        local::write(path, &folder, &pack.files)?;
    }
    Ok(SharedPack {
        link,
        pack,
        archive,
    })
}

fn check_dependencies(downloads: &[(usize, Download)]) -> Result<()> {
    for (_, file) in downloads {
        for (project, version) in &file.required {
            ensure!(
                (project.is_some() || version.is_some())
                    && downloads.iter().any(|(_, dep)| dep.source == file.source
                        && project.as_ref().is_none_or(|p| p == &dep.project)
                        && version.as_ref().is_none_or(|v| v == &dep.version)),
                "Для {} в ссылке нет обязательной зависимости {}. Добавьте её в исходную сборку.",
                file.name,
                project.as_deref().or(version.as_deref()).unwrap_or("?")
            );
        }
    }
    Ok(())
}

pub fn import(lib: &Library, link: &str, local_files: &[PathBuf]) -> Result<Instance> {
    let pack = preview_in(lib, link)?;
    let entry = Mojang::new(lib.root())?.entry(&pack.minecraft)?;
    if let Some(loader) = &pack.loader {
        loader.verify_pin(&entry.id)?;
    }
    lib.add_prepared(&entry, &pack.name, pack.loader, true, |instance, folder| {
        let game = folder.join("game");
        let mut hashes = vec![String::new(); pack.files.len()];
        local::install(&pack.files, local_files, &game, &mut hashes)?;
        let mut catalogs = BTreeMap::new();
        let mut downloads = Vec::new();
        for (i, file) in pack.files.iter().enumerate() {
            let Some(pin) = &file.pin else { continue };
            if let std::collections::btree_map::Entry::Vacant(c) = catalogs.entry(pin.source) {
                c.insert(Catalog::new(lib, instance, pin.source)?);
            }
            let catalog = &catalogs[&pin.source];
            let download = match pin.source {
                Source::Modrinth => {
                    catalog.modrinth_file(Some(&pin.project), Some(&pin.version), |candidate| {
                        candidate.filename == file.name
                            && candidate.size == file.size
                            && file.hash.matches(&candidate.hashes.sha512)
                    })?
                }
                Source::Curseforge => catalog.curse_file(&pin.project, Some(&pin.version))?,
            };
            ensure!(
                download.kind == file.kind
                    && download.project == pin.project
                    && download.version == pin.version
                    && download.name == file.name
                    && download.artifact.size == file.size,
                "Каталог не подтверждает запись {}",
                file.name
            );
            if let Some(hash) = &download.sha512 {
                hashes[i] = hash.to_ascii_lowercase();
            }
            downloads.push((i, download));
        }
        check_dependencies(&downloads)?;
        // Reject a changed catalog file before downloading if all sources publish SHA-512.
        if !downloads.is_empty()
            && hashes.iter().all(|hash| !hash.is_empty())
            && let Some(expected) = &pack.files_hash
        {
            compact::verify_files(expected, &hashes)?;
        }
        let mut index = ContentIndex::new();
        for (i, download) in downloads {
            let file = &pack.files[i];
            let cache = cache_content(lib, &catalogs[&download.source], &download)?;
            let dir = game.join(file.kind.folder());
            fs::create_dir_all(&dir)?;
            let hash = verified_copy(
                &cache,
                File::create_new(dir.join(&file.name))?,
                &download.artifact,
            )?;
            ensure!(
                file.hash.matches(&hash)
                    && download
                        .sha512
                        .as_ref()
                        .is_none_or(|expected| expected.eq_ignore_ascii_case(&hash)),
                "SHA-512 файла не совпадает с манифестом или каталогом: {}",
                file.name
            );
            hashes[i].clone_from(&hash);
            index.insert(
                content_key(download.source, file.kind, &download.project),
                download.installed(hash),
            );
        }
        if let Some(expected) = &pack.files_hash {
            compact::verify_files(expected, &hashes)?;
        }
        replace_file(&folder.join("content.json"), |f| {
            Ok(serde_json::to_writer(f, &index)?)
        })
    })
}
