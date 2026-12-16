use super::*;
use crate::catalog::{CatalogEntry, Mojang};
use crate::launch::LaunchProgress;
use crate::loaders::{self, Loader};
use crate::mods::{self, DISABLED_SUFFIX, ModFile};
use crate::storage::copy_entry;
use sha1::{Digest, Sha1};
use std::io::{ErrorKind, Read, Seek};

#[cfg(test)]
mod tests;

#[derive(Debug, Serialize)]
pub struct SkippedMod {
    name: String,
    reason: String,
}

#[derive(Debug, Serialize)]
pub struct Migration {
    pub instance: Instance,
    transferred: usize,
    skipped: Vec<SkippedMod>,
}

/// Prepare a separate instance; publish it only after its files and catalog index are ready.
pub fn migrate(
    lib: &Library,
    id: Uuid,
    version: &str,
    loader: Option<LoaderKind>,
    name: Option<&str>,
    report: impl Fn(LaunchProgress),
) -> Result<Migration> {
    let (folder, _lock) = lib.lock_instance(id)?;
    let state = lib.state()?;
    let source = state.instance(id)?;
    ensure!(
        source.version_id != version || source.loader.as_ref().map(|l| l.kind) != loader,
        "Выберите другую версию Minecraft или другой загрузчик"
    );
    report(LaunchProgress::new("Подбираем версию и загрузчик", 0, 0));
    let entry = Mojang::new(lib.root())?.entry(version)?;
    let loader = loader
        .map(|kind| loaders::resolve(kind, &entry.id))
        .transpose()?;
    migrate_prepared(lib, source, &folder, &entry, loader, name, &report)
}

fn migrate_prepared(
    lib: &Library,
    source: &Instance,
    folder: &Path,
    entry: &CatalogEntry,
    loader: Option<Loader>,
    name: Option<&str>,
    report: &impl Fn(LaunchProgress),
) -> Result<Migration> {
    mods::checked_directory(lib, folder)?;
    let mut index = read_index(folder)?;
    let mut summary = (0, Vec::new());
    let instance = lib.add_prepared(
        entry,
        name.unwrap_or(&source.name),
        loader,
        true,
        |target, staging| {
            let game = staging.join("game");
            target.memory_mib = source.memory_mib;
            report(LaunchProgress::new("Копируем игровые файлы", 0, 0));
            copy_game(lib, &folder.join("game"), &game)?;
            for art in ["banner", "thumbnail"] {
                let source_art = folder.join(art);
                if regular_file(&source_art)? {
                    copy_entry(&source_art, &staging.join(art), None)?;
                }
            }

            let (plan, transferred, skipped) = plan_mods(lib, source.id, target, &index, report)?;
            summary = (transferred, skipped);
            let mr = content_key(Source::Modrinth, ContentKind::Mod, "");
            let cf = content_key(Source::Curseforge, ContentKind::Mod, "");
            index.retain(|key, _| !key.starts_with(&mr) && !key.starts_with(&cf));
            if !plan.files.is_empty() {
                write_plan(lib, &game, plan, &mut index, report)?;
            }
            if !index.is_empty() {
                serde_json::to_writer(File::create_new(staging.join("content.json"))?, &index)?;
            }
            Ok(())
        },
    )?;
    Ok(Migration {
        instance,
        transferred: summary.0,
        skipped: summary.1,
    })
}

fn copy_game(lib: &Library, source: &Path, target: &Path) -> Result<()> {
    match source.symlink_metadata() {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        result => {
            result?;
        }
    }
    for entry in fs::read_dir(mods::checked_directory(lib, source)?)? {
        let entry = entry?;
        let name = entry.file_name();
        // Loader binaries and caches are rebuilt for the target; old mods must never be copied.
        if matches!(
            name.to_ascii_lowercase().to_str(),
            Some(
                "mods"
                    | "coremods"
                    | "jarmods"
                    | "libraries"
                    | "versions"
                    | "natives"
                    | "assets"
                    | ".fabric"
                    | ".quilt"
                    | "logs"
                    | "crash-reports"
            )
        ) {
            continue;
        }
        copy_entry(&entry.path(), &target.join(name), None)?;
    }
    Ok(())
}

type PlannedFiles = BTreeMap<(Source, String), (Download, bool)>;

#[derive(Default)]
struct Plan {
    files: PlannedFiles,
    roots: BTreeMap<(Source, bool), Vec<DraftItem>>,
    cache: BTreeMap<Source, CatalogFiles>,
}

impl Plan {
    fn add_project(
        &mut self,
        source: Source,
        project: String,
        enabled: bool,
        lookup: impl FnMut(Option<&str>, Option<&str>) -> Result<Download>,
    ) -> Result<()> {
        let roots = self.roots.entry((source, enabled)).or_default();
        if roots.iter().any(|item| item.project_id == project) {
            return Ok(());
        }
        // Disabled mods can reuse the active ones, but cannot change their versions.
        let fixed: HashMap<_, _> = self
            .files
            .values()
            .filter(|(file, active)| file.source == source && *active && !enabled)
            .map(|(file, _)| (file.project.clone(), file.version.clone()))
            .collect();
        if fixed.contains_key(&project) {
            return Ok(());
        }
        let cache = self.cache.entry(source).or_default();
        roots.push(DraftItem {
            source,
            kind: ContentKind::Mod,
            project_id: project,
            version_id: None,
            include_dependencies: false,
        });
        let resolved = resolve_projects(roots.iter(), &fixed, cache, lookup);
        let result =
            resolved.and_then(|(files, _)| merge_tree(&mut self.files, source, files, enabled));
        if result.is_err() {
            roots.pop();
        }
        result
    }
}

fn plan_mods(
    lib: &Library,
    id: Uuid,
    target: &Instance,
    index: &ContentIndex,
    report: &impl Fn(LaunchProgress),
) -> Result<(Plan, usize, Vec<SkippedMod>)> {
    let mut files = mods::list(lib, id)?;
    let mut plan = Plan::default();
    if files.is_empty() {
        return Ok((plan, 0, Vec::new()));
    }
    if target.loader.is_none() {
        let skipped = files
            .into_iter()
            .map(|file| SkippedMod {
                name: file.file_name,
                reason: "В сборке Vanilla нет загрузчика модов".into(),
            })
            .collect();
        return Ok((plan, 0, skipped));
    }
    let folder =
        content_folder(lib, id, ContentKind::Mod, false)?.context("Папка модов не найдена")?;
    let mr = Catalog::new(lib, target, Source::Modrinth)?;
    let cf = Catalog::new(lib, target, Source::Curseforge);
    // An enabled mod may need an originally disabled file. Enabled dependency trees go first.
    files.sort_by_key(|file| !file.enabled);
    let total = files.len();
    let mut skipped = Vec::new();
    for (i, file) in files.into_iter().enumerate() {
        report(LaunchProgress::new(
            "Подбираем совместимые моды",
            i as u64 + 1,
            total as u64,
        ));
        if let Err(error) = plan_mod(&mut plan, &mr, &cf, index, &folder, &file) {
            skipped.push(SkippedMod {
                name: file.file_name,
                reason: format!("{error:#}"),
            });
        }
    }
    Ok((plan, total - skipped.len(), skipped))
}

fn plan_mod(
    plan: &mut Plan,
    mr: &Catalog<'_>,
    cf: &Result<Catalog<'_>>,
    index: &ContentIndex,
    folder: &Path,
    file: &ModFile,
) -> Result<()> {
    let kind = ContentKind::Mod;
    let path = folder.join(&file.file_name);
    let (size, sha512) = sharing::fingerprint(&path, io::sink(), sharing::MAX_FILE)?;
    let base = file
        .file_name
        .strip_suffix(DISABLED_SUFFIX)
        .unwrap_or(&file.file_name);
    let pin = match sharing::recorded(index, kind, base, &sha512) {
        sharing::Origin::Catalog(_, pin) => Some(pin),
        _ => None,
    };
    let mut sources = [Source::Modrinth, Source::Curseforge];
    if pin
        .as_ref()
        .is_some_and(|pin| pin.source == Source::Curseforge)
    {
        sources.reverse();
    }
    let mut reasons = Vec::new();
    for source in sources {
        let known = pin.as_ref().filter(|pin| pin.source == source);
        let result = (|| {
            let catalog = match source {
                Source::Modrinth => mr,
                Source::Curseforge => cf.as_ref().map_err(|e| anyhow::anyhow!("{e:#}"))?,
            };
            let project = if let Some(pin) = known {
                Some(pin.project.clone())
            } else {
                match source {
                    Source::Modrinth => modrinth_project(catalog, &sha512, size)?,
                    Source::Curseforge => curse_project(catalog, &path, size)?,
                }
            };
            let project = project.context("мод не опознан по контрольной сумме")?;
            plan.add_project(source, project, file.enabled, |project, pin| {
                catalog.file(project, pin)
            })
        })();
        match result {
            Ok(()) => return Ok(()),
            Err(error) => reasons.push(format!(
                "{}: {error:#}",
                match source {
                    Source::Modrinth => "Modrinth",
                    Source::Curseforge => "CurseForge",
                }
            )),
        }
    }
    bail!("{}", reasons.join("; "))
}

fn merge_tree(
    plan: &mut PlannedFiles,
    source: Source,
    files: Vec<Download>,
    enabled: bool,
) -> Result<()> {
    let keep = |file: &Download, active| file.source != source || active != enabled;
    let mut names: HashMap<_, _> = plan
        .values()
        .filter(|(file, active)| keep(file, *active))
        .map(|(file, _)| {
            (
                (file.kind.folder(), file.name.to_ascii_lowercase()),
                &file.artifact,
            )
        })
        .collect();
    for file in &files {
        let key = (file.kind.folder(), file.name.to_ascii_lowercase());
        if let Some(old) = names.insert(key, &file.artifact) {
            ensure!(
                old.size == file.artifact.size
                    && old.sha1.eq_ignore_ascii_case(&file.artifact.sha1),
                "Разные файлы дополнений называются {}",
                file.name
            );
        }
    }
    plan.retain(|_, (file, active)| keep(file, *active));
    plan.extend(
        files
            .into_iter()
            .map(|file| ((file.source, file.project.clone()), (file, enabled))),
    );
    Ok(())
}

fn write_plan(
    lib: &Library,
    game: &Path,
    plan: Plan,
    index: &mut ContentIndex,
    report: &impl Fn(LaunchProgress),
) -> Result<()> {
    let client = remote::client()?;
    let mut files: Vec<_> = plan.files.into_values().collect();
    files.sort_by_key(|(_, enabled)| !enabled);
    let total = files.len() as u64;
    let mut written = HashMap::new();
    for (i, (mut file, enabled)) in files.into_iter().enumerate() {
        report(LaunchProgress::new(
            "Загружаем файлы модов",
            i as u64 + 1,
            total,
        ));
        ensure!(
            file.kind.status(&file.name) == Some(true),
            "Некорректное имя файла дополнения"
        );
        let key = (
            file.kind.folder(),
            file.artifact.sha1.to_ascii_lowercase(),
            file.artifact.size,
        );
        let (name, sha512) = match written.entry(key) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let dir = game.join(file.kind.folder());
                fs::create_dir_all(&dir)?;
                let target = dir.join(if enabled {
                    file.name.clone()
                } else {
                    format!("{}{DISABLED_SUFFIX}", file.name)
                });
                let sha512 = if regular_file(&target)? {
                    sharing::verified_copy(&target, io::sink(), &file.artifact)?
                } else {
                    let cache =
                        cache_artifact(lib, &client, &file.artifact, cdn_hosts(file.source))?;
                    sharing::verified_copy(&cache, File::create_new(&target)?, &file.artifact)?
                };
                entry.insert((file.name.clone(), sha512))
            }
        };
        ensure!(
            file.sha512
                .as_ref()
                .is_none_or(|expected| expected.eq_ignore_ascii_case(sha512)),
            "SHA-512 файла {} не совпадает с каталогом",
            file.name
        );
        file.name.clone_from(name);
        index.insert(
            content_key(file.source, file.kind, &file.project),
            file.installed(sha512.clone()),
        );
    }
    Ok(())
}

fn modrinth_project(catalog: &Catalog<'_>, sha512: &str, size: u64) -> Result<Option<String>> {
    let response = catalog
        .client
        .get(format!("{MODRINTH}/version_file/{sha512}"))
        .query(&[("algorithm", "sha512")])
        .send()?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let version: MrVersion =
        serde_json::from_slice(&remote::bytes(response.error_for_status()?, 8 << 20)?)?;
    Ok(version
        .files
        .iter()
        .any(|file| file.size == size && file.hashes.sha512.eq_ignore_ascii_case(sha512))
        .then_some(version.project_id))
}

fn curse_project(catalog: &Catalog<'_>, path: &Path, size: u64) -> Result<Option<String>> {
    let (fingerprint, sha1) = curse_fingerprint(File::open(path)?, size)?;
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Matches {
        exact_matches: Vec<Match>,
    }
    #[derive(Deserialize)]
    struct Match {
        file: CurseFile,
    }
    let response: CurseData<Matches> = json(
        catalog
            .curse_request(Method::POST, "fingerprints/432")?
            .json(&serde_json::json!({ "fingerprints": [fingerprint] })),
    )?;
    // A CurseForge fingerprint alone is not a cryptographic identification.
    let mut projects = response
        .data
        .exact_matches
        .into_iter()
        .map(|m| m.file)
        .filter(|file| {
            file.file_length == size
                && file
                    .hashes
                    .iter()
                    .any(|h| h.algo == 1 && h.value.eq_ignore_ascii_case(&sha1))
        })
        .map(|file| file.mod_id);
    let Some(project) = projects.next() else {
        return Ok(None);
    };
    ensure!(
        projects.all(|other| other == project),
        "Несколько проектов с одинаковым файлом"
    );
    Ok(Some(project.to_string()))
}

// CurseForge uses MurmurHash2 (seed 1) on bytes with ASCII whitespace removed.
pub(super) fn curse_fingerprint(mut input: impl Read + Seek, size: u64) -> Result<(u32, String)> {
    const M: u32 = 0x5bd1e995;
    let keep = |byte: u8| !matches!(byte, 9 | 10 | 13 | 32);
    let mut buffer = [0; 32 * 1024];
    let mut length = 0u64;
    let mut count = 0u64;
    let mut sha1 = Sha1::new();
    loop {
        let n = input.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        count += n as u64;
        ensure!(count <= size, "Файл мода изменился при чтении");
        length += buffer[..n].iter().filter(|&&b| keep(b)).count() as u64;
        sha1.update(&buffer[..n]);
    }
    ensure!(count == size, "Файл мода изменился при чтении");
    input.rewind()?;
    let mut input = input.take(size);
    let mut hash = 1 ^ length as u32;
    let mut word = 0u32;
    let mut bits = 0;
    loop {
        let n = input.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        for byte in buffer[..n].iter().copied().filter(|&b| keep(b)) {
            word |= u32::from(byte) << bits;
            bits += 8;
            if bits == 32 {
                word = word.wrapping_mul(M);
                word ^= word >> 24;
                hash = hash.wrapping_mul(M) ^ word.wrapping_mul(M);
                bits = 0;
                word = 0;
            }
        }
    }
    if bits != 0 {
        hash = (hash ^ word).wrapping_mul(M);
    }
    hash ^= hash >> 13;
    hash = hash.wrapping_mul(M);
    Ok((hash ^ (hash >> 15), format!("{:x}", sha1.finalize())))
}
