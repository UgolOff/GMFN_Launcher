use super::*;
use crate::mods::{DISABLED_SUFFIX, list_files};
use chrono::{DateTime, FixedOffset};
use serde_json::json;
use std::time::{Duration, Instant};

mod repair;
pub use repair::repair;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Current {
    kind: ContentKind,
    pub(super) file_name: String,
    pub(super) sha512: String,
    source: Source,
    project: String,
    version: String,
    label: String,
    date: String,
    #[serde(skip)]
    incompatible: bool,
    #[serde(skip)]
    rules: Rules,
}

impl Current {
    pub(super) fn base_name(&self) -> &str {
        self.file_name
            .strip_suffix(DISABLED_SUFFIX)
            .unwrap_or(&self.file_name)
    }
    fn key(&self) -> String {
        content_key(self.source, self.kind, &self.project)
    }
    fn same_file(&self, other: &Self) -> bool {
        self.source == other.source
            && self.kind == other.kind
            && self.project == other.project
            && self.version == other.version
            && self.sha512 == other.sha512
            && self.file_name == other.file_name
    }
}

#[derive(Serialize)]
pub struct Version {
    id: String,
    label: String,
    date: String,
    stable: bool,
    #[serde(skip)]
    rules: Rules,
}

#[derive(Clone, Default)]
struct Rules {
    pins: Vec<(String, String)>,
    conflicts: Vec<(Option<String>, Option<String>)>,
}

impl Rules {
    fn excludes(&self, project: &str, version: &str) -> bool {
        self.conflicts.iter().any(|(id, pin)| {
            (id.is_some() || pin.is_some())
                && id.as_deref().is_none_or(|id| id == project)
                && pin.as_deref().is_none_or(|pin| pin == version)
        })
    }

    fn rejects(&self, project: &str, version: &str) -> bool {
        self.pins
            .iter()
            .any(|(id, pin)| id == project && pin != version)
            || self.excludes(project, version)
    }
}

#[derive(Serialize)]
pub struct Update {
    current: Current,
    target: Version,
    rollback: bool,
}
#[derive(Serialize, Default)]
pub struct Report {
    pub updates: Vec<Update>,
    pub warnings: Vec<String>,
    unknown: usize,
}
#[derive(Serialize)]
pub struct History {
    current: Current,
    versions: Vec<Version>,
}
#[derive(Deserialize)]
pub struct Selection {
    current: Current,
    version: String,
}

fn timestamp(date: &str) -> Option<DateTime<FixedOffset>> {
    DateTime::parse_from_rfc3339(date).ok()
}

fn newer(current: &Current, target: &Version) -> bool {
    target.stable
        && target.id != current.version
        && matches!((timestamp(&current.date), timestamp(&target.date)), (Some(old),Some(new)) if new > old)
}

impl Current {
    fn active_mod(&self) -> bool {
        self.kind == ContentKind::Mod && !self.file_name.ends_with(DISABLED_SUFFIX)
    }

    fn conflicts_with(
        &self,
        candidate: &Version,
        files: &[Current],
        updates: &HashMap<String, Version>,
    ) -> bool {
        self.active_mod()
            && files.iter().any(|other| {
                if !other.active_mod()
                    || other.source != self.source
                    || other.project == self.project
                {
                    return false;
                }
                let (version, rules) = updates
                    .get(&other.file_name)
                    .map_or((&other.version, &other.rules), |v| (&v.id, &v.rules));
                rules.rejects(&self.project, &candidate.id)
                    || candidate.rules.rejects(&other.project, version)
            })
    }
}

// A pin identifies the dependency to repair. For explicit exclusions try the newer file first.
fn needs_repair(file: &Current, files: &[Current]) -> bool {
    file.incompatible
        || (file.active_mod()
            && files.iter().any(|other| {
                if !other.active_mod()
                    || other.source != file.source
                    || other.project == file.project
                {
                    return false;
                }
                other
                    .rules
                    .pins
                    .iter()
                    .any(|(project, pin)| project == &file.project && pin != &file.version)
                    || ((file.rules.excludes(&other.project, &other.version)
                        || other.rules.excludes(&file.project, &file.version))
                        && (timestamp(&file.date), &file.project)
                            > (timestamp(&other.date), &other.project))
            }))
}

fn compatible(instance: &Instance, kind: ContentKind, v: &MrVersion) -> bool {
    v.game_versions.contains(&instance.version_id)
        && (kind != ContentKind::Mod
            || instance.loader.as_ref().is_some_and(|loader| {
                v.loaders.iter().any(|l| {
                    l == loader.kind.slug() || (loader.kind == LoaderKind::Quilt && l == "fabric")
                })
            }))
        && v.files
            .iter()
            .any(|f| kind.status(&f.filename) == Some(true))
}

impl From<MrVersion> for Version {
    fn from(v: MrVersion) -> Self {
        let mut rules = Rules::default();
        for dep in v.dependencies {
            match (dep.dependency_type.as_str(), dep.project_id, dep.version_id) {
                ("required", Some(id), Some(pin)) => rules.pins.push((id, pin)),
                ("incompatible", id, pin) => rules.conflicts.push((id, pin)),
                _ => (),
            }
        }
        Self {
            rules,
            label: if v.version_number.is_empty() {
                v.id.clone()
            } else {
                v.version_number
            },
            id: v.id,
            date: v.date_published,
            stable: v.version_type == "release",
        }
    }
}
impl From<CurseFile> for Version {
    fn from(v: CurseFile) -> Self {
        Self {
            rules: Rules {
                conflicts: v
                    .dependencies
                    .into_iter()
                    .filter(|d| d.relation_type == 5)
                    .map(|d| (Some(d.mod_id.to_string()), None))
                    .collect(),
                ..Rules::default()
            },
            label: if v.display_name.is_empty() {
                v.file_name
            } else {
                v.display_name
            },
            id: v.id.to_string(),
            date: v.file_date,
            stable: v.release_type == 1,
        }
    }
}

struct Local {
    kind: ContentKind,
    name: String,
    path: PathBuf,
    size: u64,
    hash: String,
    source: Option<Source>,
}

impl Local {
    fn identified(
        &self,
        source: Source,
        project: String,
        v: Version,
        incompatible: bool,
    ) -> Current {
        Current {
            kind: self.kind,
            file_name: self.name.clone(),
            sha512: self.hash.clone(),
            source,
            project,
            version: v.id,
            label: v.label,
            date: v.date,
            incompatible,
            rules: v.rules,
        }
    }
}

fn modrinth_matches(
    client: &Client,
    instance: &Instance,
    files: &[&Local],
) -> Result<Vec<Current>> {
    let hashes: Vec<_> = files.iter().map(|f| &f.hash).collect();
    let mut found: HashMap<String, MrVersion> = json(
        client
            .post(format!("{MODRINTH}/version_files"))
            .timeout(Duration::from_secs(6))
            .json(&json!({"hashes":hashes,"algorithm":"sha512"})),
    )?;
    Ok(files
        .iter()
        .filter_map(|f| {
            let v = found.remove(&f.hash)?;
            v.files
                .iter()
                .any(|a| {
                    a.size == f.size
                        && a.hashes.sha512.eq_ignore_ascii_case(&f.hash)
                        && f.kind.status(&a.filename) == Some(true)
                })
                .then(|| {
                    let incompatible =
                        f.kind == ContentKind::Mod && !compatible(instance, f.kind, &v);
                    f.identified(
                        Source::Modrinth,
                        v.project_id.clone(),
                        v.into(),
                        incompatible,
                    )
                })
        })
        .collect())
}

fn curse_matches(catalog: &Catalog<'_>, files: &[&Local]) -> Result<Vec<Current>> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Matches {
        exact_matches: Vec<Match>,
    }
    #[derive(Deserialize)]
    struct Match {
        file: CurseFile,
    }
    let mut by_sha1 = HashMap::new();
    let mut fingerprints = Vec::new();
    for file in files {
        let (fingerprint, sha1) = migration::curse_fingerprint(File::open(&file.path)?, file.size)?;
        fingerprints.push(fingerprint);
        by_sha1.insert(sha1, file);
    }
    let found: CurseData<Matches> = json(
        catalog
            .curse_request(Method::POST, "fingerprints/432")?
            .timeout(Duration::from_secs(6))
            .json(&json!({"fingerprints":fingerprints})),
    )?;
    Ok(found
        .data
        .exact_matches
        .into_iter()
        .filter_map(|m| {
            let v = m.file;
            let sha1 = &v.hashes.iter().find(|h| h.algo == 1)?.value;
            let f = by_sha1.remove(&sha1.to_ascii_lowercase())?;
            (v.file_length == f.size && f.kind.status(&v.file_name) == Some(true)).then(|| {
                // Fingerprint results don't reliably identify the loader; don't guess.
                let incompatible = f.kind == ContentKind::Mod
                    && !v.game_versions.is_empty()
                    && !v.game_versions.contains(&catalog.instance.version_id);
                f.identified(
                    Source::Curseforge,
                    v.mod_id.to_string(),
                    v.into(),
                    incompatible,
                )
            })
        })
        .collect())
}

// Resolve local and imported files by digest too. Only send hashes, never paths or file contents.
fn identify(
    lib: &Library,
    instance: &Instance,
    only: &[(ContentKind, &str)],
    report: &mut Report,
    progress: impl Fn(LaunchProgress),
    skip_mods: bool,
) -> Result<Vec<Current>> {
    let id = instance.id;
    let game = lib.game_dir(id)?;
    let index = read_index(game.parent().context("Нет папки сборки")?)?;
    let mut files = Vec::new();
    for kind in [
        ContentKind::Mod,
        ContentKind::Resourcepack,
        ContentKind::Shader,
    ] {
        if kind == ContentKind::Mod && (skip_mods || instance.loader.is_none()) {
            continue;
        }
        let Some(folder) = content_folder(lib, id, kind, false)? else {
            continue;
        };
        let items = list_files(lib, id, kind)?;
        let total = items.len() as u64;
        for (i, item) in items.into_iter().enumerate() {
            let name = item.file_name;
            if !only.is_empty() && !only.contains(&(kind, name.as_str())) {
                continue;
            }
            let path = folder.join(&name);
            let (size, hash) = sharing::fingerprint(&path, io::sink(), sharing::MAX_FILE)?;
            progress(LaunchProgress::new(
                format!("Проверка обновлений · {name}"),
                i as u64 + 1,
                total,
            ));
            let base = name.strip_suffix(DISABLED_SUFFIX).unwrap_or(&name);
            let source = match sharing::recorded(&index, kind, base, &hash) {
                sharing::Origin::Catalog(_, p) => Some(p.source),
                sharing::Origin::Changed => {
                    report.unknown += 1;
                    continue;
                }
                sharing::Origin::Local => None,
            };
            files.push(Local {
                kind,
                name,
                path,
                size,
                hash,
                source,
            });
        }
    }
    if files.is_empty() {
        return Ok(vec![]);
    }
    progress(LaunchProgress::new("Сверка файлов с каталогами", 0, 0));
    let client = remote::client()?;
    let mut known = Vec::new();
    let mr: Vec<_> = files
        .iter()
        .filter(|f| f.source != Some(Source::Curseforge))
        .collect();
    for batch in mr.chunks(64) {
        match modrinth_matches(&client, instance, batch) {
            Ok(found) => known.extend(found),
            Err(_) => {
                report.warnings.push("Modrinth недоступен".into());
                break;
            }
        }
    }
    let cf: Vec<_> = files
        .iter()
        .filter(|f| f.source != Some(Source::Modrinth) && !known.iter().any(|k| k.sha512 == f.hash))
        .collect();
    if !cf.is_empty() {
        match Catalog::new(lib, instance, Source::Curseforge) {
            Ok(catalog) => {
                for batch in cf.chunks(64) {
                    match curse_matches(&catalog, batch) {
                        Ok(found) => known.extend(found),
                        Err(_) => {
                            report.warnings.push("CurseForge недоступен".into());
                            break;
                        }
                    }
                }
            }
            Err(_) => report
                .warnings
                .push("Для проверки CurseForge нужен ключ приложения".into()),
        }
    }
    report.unknown += files.len().saturating_sub(known.len());
    Ok(known)
}

fn latest_mr(catalog: &Catalog<'_>, files: &[&Current], mods: bool) -> Result<Vec<Update>> {
    let hashes: Vec<_> = files.iter().map(|f| &f.sha512).collect();
    let mut loaders = Vec::new();
    if mods {
        let loader = catalog.loader()?;
        loaders.push(loader.slug());
        if loader == LoaderKind::Quilt {
            loaders.push("fabric");
        }
    }
    let mut found: HashMap<String, MrVersion> = json(
        catalog
            .client
            .post(format!("{MODRINTH}/version_files/update"))
            .timeout(Duration::from_secs(6))
            .json(&json!({
                "hashes": hashes, "algorithm": "sha512", "loaders": loaders,
                "game_versions": [catalog.instance.version_id], "version_types": ["release"]
            })),
    )?;
    Ok(files
        .iter()
        .filter_map(|&current| {
            let v = found.remove(&current.sha512)?;
            if v.project_id != current.project || !compatible(catalog.instance, current.kind, &v) {
                return None;
            }
            let target = v.into();
            newer(current, &target).then(|| Update {
                current: current.clone(),
                target,
                rollback: false,
            })
        })
        .collect())
}

pub fn check(lib: &Library, id: Uuid) -> Result<Report> {
    check_with_progress(lib, id, false, |_| {})
}

pub fn check_with_progress(
    lib: &Library,
    id: Uuid,
    before_launch: bool,
    report_progress: impl Fn(LaunchProgress),
) -> Result<Report> {
    report_progress(LaunchProgress::new("Проверка обновлений дополнений", 0, 0));
    let state = lib.state()?;
    let instance = state.instance(id)?;
    let mut report = Report::default();
    let game = lib.game_dir(id)?;
    let index = read_index(game.parent().context("Нет папки сборки")?)?;
    let excluded = |current: &Current| {
        current.kind == ContentKind::Mod
            && mod_update_excluded(
                instance,
                current.base_name(),
                &current.sha512,
                is_held(&index, current),
            )
    };
    let files = identify(
        lib,
        instance,
        &[],
        &mut report,
        &report_progress,
        before_launch && instance.skip_mod_update_check,
    )?;
    if files.is_empty() {
        return Ok(report);
    }
    report_progress(LaunchProgress::new("Поиск версий в каталогах", 0, 0));
    let mr = Catalog::new(lib, instance, Source::Modrinth)?;
    for mods in [true, false] {
        let group: Vec<_> = files
            .iter()
            .filter(|f| {
                !f.incompatible
                    && !excluded(f)
                    && f.source == Source::Modrinth
                    && (f.kind == ContentKind::Mod) == mods
            })
            .collect();
        for batch in group.chunks(64) {
            match latest_mr(&mr, batch, mods) {
                Ok(updates) => report.updates.extend(updates),
                Err(_) => {
                    report
                        .warnings
                        .push("Не все версии Modrinth удалось проверить".into());
                    break;
                }
            }
        }
    }
    let cf: Vec<_> = files
        .iter()
        .filter(|f| !f.incompatible && !excluded(f) && f.source == Source::Curseforge)
        .cloned()
        .collect();
    if !cf.is_empty() {
        use rayon::prelude::*;
        let catalog = Catalog::new(lib, instance, Source::Curseforge)?;
        let start = Instant::now();
        let results = rayon::ThreadPoolBuilder::new()
            .num_threads(4)
            .build()?
            .install(|| {
                cf.into_par_iter()
                    .map(|current| -> Result<_> {
                        ensure!(
                            start.elapsed() < Duration::from_secs(15),
                            "Проверка заняла слишком много времени"
                        );
                        let project = current.project.parse()?;
                        let latest = select_curse_file(None, |offset| {
                            ensure!(
                                start.elapsed() < Duration::from_secs(15),
                                "Истекло время проверки"
                            );
                            catalog.curse_files_with_timeout(
                                project,
                                current.kind,
                                offset,
                                Duration::from_secs(6),
                            )
                        })?;
                        Ok(latest
                            .map(Version::from)
                            .filter(|v| newer(&current, v))
                            .map(|target| Update {
                                current,
                                target,
                                rollback: false,
                            }))
                    })
                    .collect::<Vec<_>>()
            });
        if results.iter().any(Result::is_err) {
            report
                .warnings
                .push("Не все версии CurseForge удалось проверить".into());
        }
        report
            .updates
            .extend(results.into_iter().flatten().flatten());
    }
    let deadline = Instant::now() + Duration::from_secs(15);
    reconcile(
        &files,
        &mut report,
        |current| !excluded(current),
        |current| {
            report_progress(LaunchProgress::new(
                format!("Подбор совместимой версии · {}", current.file_name),
                0,
                0,
            ));
            let catalog = Catalog::new(lib, instance, current.source)?;
            compatible_versions(&catalog, current, Some(deadline))
        },
    );
    Ok(report)
}

fn reconcile(
    files: &[Current],
    report: &mut Report,
    eligible: impl Fn(&Current) -> bool,
    mut versions: impl FnMut(&Current) -> Result<Vec<Version>>,
) {
    // Within the mods folder a filename identifies one local file, even across catalogs.
    let mut proposed = HashMap::new();
    report.updates = std::mem::take(&mut report.updates)
        .into_iter()
        .filter_map(|update| {
            if update.current.kind != ContentKind::Mod {
                return Some(update);
            }
            proposed.insert(update.current.file_name, update.target);
            None
        })
        .collect();
    for current in files.iter().filter(|f| f.kind == ContentKind::Mod) {
        if let Some(target) = proposed.get(&current.file_name)
            && !current.conflicts_with(target, files, &proposed)
        {
            continue;
        }
        if !eligible(current) {
            continue;
        }
        let repair = needs_repair(current, files);
        if proposed.remove(&current.file_name).is_none() && !repair {
            continue;
        }
        let Ok(options) = versions(current) else {
            report.warnings.push(format!(
                "{}: не удалось проверить совместимые версии.",
                current.file_name
            ));
            continue;
        };
        let target = options.into_iter().find(|v| {
            (newer(current, v) || (repair && v.stable && older(current, v)))
                && !current.conflicts_with(v, files, &proposed)
        });
        if let Some(target) = target {
            proposed.insert(current.file_name.clone(), target);
        } else {
            report.warnings.push(format!(
                "{}: нет совместимой замены, файл сохранён.",
                current.file_name
            ));
        }
    }
    // Dropping a proposed update can invalidate another one that relies on it.
    while let Some(skipped) = files.iter().find(|f| {
        f.active_mod()
            && proposed
                .get(&f.file_name)
                .is_some_and(|target| f.conflicts_with(target, files, &proposed))
    }) {
        proposed.remove(&skipped.file_name);
        report.warnings.push(format!(
            "{}: сохранена установленная версия из-за конфликта зависимостей.",
            skipped.file_name
        ));
    }
    for current in files.iter().filter(|f| f.kind == ContentKind::Mod) {
        if let Some(target) = proposed.remove(&current.file_name) {
            report.updates.push(Update {
                current: current.clone(),
                rollback: older(current, &target),
                target,
            });
        }
    }
}

pub(super) fn exclusion_key(name: &str, digest: &str) -> String {
    format!("{name}:{digest}")
}

pub(super) fn mod_update_excluded(
    instance: &Instance,
    name: &str,
    digest: &str,
    held: bool,
) -> bool {
    instance
        .mod_update_exclusions
        .get(&exclusion_key(name, digest))
        .copied()
        .unwrap_or(held)
}

pub fn set_mod_update_excluded(
    lib: &Library,
    id: Uuid,
    file_name: &str,
    excluded: bool,
) -> Result<()> {
    ensure!(
        ContentKind::Mod.status(file_name).is_some(),
        "Некорректное имя файла мода"
    );
    let (_, _lock) = lib.lock_instance(id)?;
    let folder = content_folder(lib, id, ContentKind::Mod, false)?.context("Нет папки модов")?;
    let path = folder.join(file_name);
    ensure!(regular_file(&path)?, "Файл мода не найден");
    let (_, digest) = sharing::fingerprint(&path, io::sink(), sharing::MAX_FILE)?;
    let name = file_name.strip_suffix(DISABLED_SUFFIX).unwrap_or(file_name);
    lib.set_mod_update_exclusion(id, exclusion_key(name, &digest), excluded)
}

fn is_held(index: &ContentIndex, current: &Current) -> bool {
    matches!(index.get(&current.key()), Some(InstalledFile::Pinned { hold: true, version, sha512, .. })
        if version == &current.version && sha512 == &current.sha512)
}

impl Current {
    pub(super) fn is_downgrade(&self, date: &str) -> bool {
        matches!((timestamp(date), timestamp(&self.date)), (Some(target), Some(current)) if target < current)
    }
}

fn older(current: &Current, target: &Version) -> bool {
    target.id != current.version && current.is_downgrade(&target.date)
}

pub fn history(lib: &Library, id: Uuid, file_name: &str) -> Result<History> {
    let state = lib.state()?;
    let instance = state.instance(id)?;
    let mut report = Report::default();
    let current = identify(
        lib,
        instance,
        &[(ContentKind::Mod, file_name)],
        &mut report,
        |_| {},
        false,
    )?
    .pop()
    .with_context(|| {
        format!(
            "Не удалось определить версию мода. {}",
            report.warnings.join(". ")
        )
    })?;
    let catalog = Catalog::new(lib, instance, current.source)?;
    let mut versions = compatible_versions(&catalog, &current, None)?;
    versions.retain(|v| older(&current, v));
    Ok(History { current, versions })
}

fn compatible_versions(
    catalog: &Catalog<'_>,
    current: &Current,
    deadline: Option<Instant>,
) -> Result<Vec<Version>> {
    let instance = catalog.instance;
    let timeout = || -> Result<Duration> {
        match deadline {
            Some(deadline) => deadline
                .checked_duration_since(Instant::now())
                .filter(|left| !left.is_zero())
                .map(|left| left.min(Duration::from_secs(6)))
                .context("Истекло время проверки"),
            None => Ok(Duration::from_secs(120)),
        }
    };
    let mut versions = Vec::new();
    match current.source {
        Source::Modrinth => {
            let project = identifier(&current.project)?;
            let list: Vec<MrVersion> = json(
                catalog
                    .client
                    .get(format!("{MODRINTH}/project/{project}/version"))
                    .timeout(timeout()?)
                    .query(&[(
                        "game_versions",
                        serde_json::to_string(&[&instance.version_id])?,
                    )]),
            )?;
            versions.extend(
                list.into_iter()
                    .filter(|v| {
                        v.project_id == project && compatible(instance, ContentKind::Mod, v)
                    })
                    .map(Version::from),
            );
        }
        Source::Curseforge => {
            let mut next = Some(0);
            while let Some(offset) = next {
                let page = catalog.curse_files_with_timeout(
                    current.project.parse()?,
                    current.kind,
                    offset,
                    timeout()?,
                )?;
                versions.extend(page.files.into_iter().map(Version::from));
                next = page.next_offset;
            }
        }
    }
    versions.sort_by_key(|v| std::cmp::Reverse(timestamp(&v.date)));
    Ok(versions)
}

pub fn apply(lib: &Library, id: Uuid, items: Vec<Selection>) -> Result<()> {
    apply_with_progress(lib, id, items, |_| {})
}

pub fn apply_with_progress(
    lib: &Library,
    id: Uuid,
    items: Vec<Selection>,
    report_progress: impl Fn(LaunchProgress),
) -> Result<()> {
    ensure!(!items.is_empty(), "Выберите дополнения");
    report_progress(LaunchProgress::new("Проверка выбранных версий", 0, 0));
    let state = lib.state()?;
    let instance = state.instance(id)?;
    let mut only: Vec<_> = items
        .iter()
        .map(|s| (s.current.kind, s.current.file_name.as_str()))
        .collect();
    // Recheck reverse dependencies against the actual selection, including unchanged mods.
    let installed = if items.iter().any(|s| s.current.active_mod()) {
        list_files(lib, id, ContentKind::Mod)?
    } else {
        vec![]
    };
    only.extend(
        installed
            .iter()
            .filter(|m| m.enabled)
            .map(|m| (ContentKind::Mod, m.file_name.as_str())),
    );
    let verified = identify(
        lib,
        instance,
        &only,
        &mut Report::default(),
        &report_progress,
        false,
    )?;
    let mut changes = HashMap::new();
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for item in items {
        let current = item.current;
        ensure!(
            verified.iter().any(|v| v.same_file(&current)) && current.version != item.version,
            "Не удалось подтвердить исходную версию {}. Повторите проверку",
            current.file_name
        );
        groups.entry(current.source).or_default().push(DraftItem {
            source: current.source,
            kind: current.kind,
            project_id: current.project.clone(),
            version_id: Some(item.version),
            include_dependencies: false,
        });
        ensure!(
            changes.insert(current.key(), current).is_none(),
            "Проект выбран дважды"
        );
    }
    let game = lib.game_dir(id)?;
    let index = read_index(game.parent().context("Нет папки сборки")?)?;
    let mut plans = Vec::new();
    for (source, roots) in groups {
        let catalog = Catalog::new(lib, instance, source)?;
        let mut fixed: HashMap<_, _> = verified
            .iter()
            .filter(|f| f.active_mod() && f.source == source && !changes.contains_key(&f.key()))
            .map(|f| (f.project.clone(), f.version.clone()))
            .collect();
        let prefix = content_key(source, ContentKind::Mod, "");
        for (key, entry) in &index {
            if let Some(project) = key.strip_prefix(&prefix)
                && !fixed.contains_key(project)
                && !changes.contains_key(key)
                && let InstalledFile::Pinned {
                    name,
                    version,
                    sha512,
                    ..
                } = entry
                && ContentKind::Mod.status(name) == Some(true)
                && let Some(dir) = content_folder(lib, id, ContentKind::Mod, false)?
                && regular_file(&dir.join(name))?
                && sharing::fingerprint(&dir.join(name), io::sink(), sharing::MAX_FILE)?.1
                    == *sha512
            {
                fixed.insert(project.to_owned(), version.clone());
            }
        }
        let (mut files, missing) =
            resolve_projects(&roots, &fixed, &mut HashMap::new(), |project, pin| {
                catalog.file(project, pin)
            })?;
        ensure!(
            missing.is_empty(),
            "Недоступны обязательные зависимости: {}",
            missing.join(", ")
        );
        validate_plan(&files, &changes, &verified, &fixed)?;
        for file in &mut files {
            // Minecraft and shader loaders store the selected ZIP by its local filename.
            if file.kind != ContentKind::Mod
                && let Some(old) =
                    changes.get(&content_key(catalog.source, file.kind, &file.project))
            {
                file.name = old.base_name().to_owned();
            }
        }
        plans.push((catalog, files));
    }
    let downloads = download_plans(lib, plans, &report_progress)?;
    report_progress(LaunchProgress::new("Замена файлов дополнений", 0, 0));
    publish_changes(lib, id, &downloads, &changes)?;
    Ok(())
}

fn validate_plan(
    files: &[Download],
    changes: &HashMap<String, Current>,
    verified: &[Current],
    fixed: &HashMap<String, String>,
) -> Result<()> {
    let mut active = fixed.clone();
    for file in files.iter().filter(|f| f.kind == ContentKind::Mod) {
        let key = content_key(file.source, file.kind, &file.project);
        if changes.get(&key).is_some_and(|old| !old.active_mod()) {
            continue;
        }
        for old in verified.iter().filter(|old| {
            old.active_mod() && old.source == file.source && !changes.contains_key(&old.key())
        }) {
            ensure!(
                !old.rules.rejects(&file.project, &file.version),
                "{} несовместим с {}. Измените выбор обновлений.",
                old.file_name,
                file.name
            );
        }
        active.insert(file.project.clone(), file.version.clone());
    }
    for file in files
        .iter()
        .filter(|f| f.kind == ContentKind::Mod && active.contains_key(&f.project))
    {
        let rules = Rules {
            conflicts: file.conflicts.clone(),
            ..Rules::default()
        };
        for (project, version) in &active {
            ensure!(
                !rules.excludes(project, version),
                "{} несовместим с проектом {project}.",
                file.name
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha1::{Digest, Sha1};

    pub(super) fn current(name: &str) -> Current {
        Current {
            kind: ContentKind::Mod,
            file_name: name.into(),
            sha512: format!("{:x}", sha2::Sha512::digest(b"old")),
            source: Source::Modrinth,
            project: "p".into(),
            version: "v1".into(),
            label: "1".into(),
            date: "2025-01-01T00:00:00Z".into(),
            incompatible: false,
            rules: Rules::default(),
        }
    }

    #[test]
    fn repairs_pinned_dependency_and_keeps_working_version() {
        let mut owner = current("owner.jar");
        owner.project = "owner".into();
        owner.rules.pins.push(("p".into(), "v0".into()));
        let mut files = [owner, current("library.jar")];
        let version = |id: &str, date: &str| Version {
            id: id.into(),
            label: id.into(),
            date: date.into(),
            stable: true,
            rules: Rules::default(),
        };
        let mut report = Report::default();
        reconcile(
            &files,
            &mut report,
            |_| true,
            |_| Ok(vec![version("v0", "2024-01-01T00:00:00Z")]),
        );
        assert_eq!(report.updates.len(), 1);
        assert!(report.updates[0].rollback);
        assert_eq!(report.updates[0].target.id, "v0");
        files[1].version = "v0".into();
        report.updates = vec![Update {
            current: files[1].clone(),
            target: version("v2", "2026-01-01T00:00:00Z"),
            rollback: false,
        }];
        reconcile(&files, &mut report, |_| true, |_| Ok(vec![]));
        assert!(report.updates.is_empty());
        files[0].file_name.push_str(DISABLED_SUFFIX);
        assert!(!files[1].conflicts_with(
            &version("v2", "2026-01-01T00:00:00Z"),
            &files,
            &HashMap::new()
        ));
    }

    #[test]
    fn skips_conflicting_and_unstable_releases_when_repairing() {
        let mut files = [current("a.jar"), current("b.jar")];
        files[0].incompatible = true;
        files[1].project = "b".into();
        let mut report = Report::default();
        reconcile(
            &files,
            &mut report,
            |_| true,
            |_| {
                let mut versions = vec![];
                for id in ["blocked", "beta", "safe"] {
                    let mut rules = Rules::default();
                    if id == "blocked" {
                        rules.conflicts.push((Some("b".into()), None));
                    }
                    versions.push(Version {
                        id: id.into(),
                        label: id.into(),
                        date: "2024-01-01T00:00:00Z".into(),
                        stable: id != "beta",
                        rules,
                    });
                }
                Ok(versions)
            },
        );
        assert_eq!(report.updates.len(), 1);
        assert_eq!(report.updates[0].target.id, "safe");
    }

    #[test]
    fn updates_require_a_newer_stable_release() {
        let old = current("a.jar");
        let mut target = Version {
            id: "v2".into(),
            label: "2".into(),
            date: "2025-01-01T01:00:00+02:00".into(),
            stable: true,
            rules: Rules::default(),
        };
        assert!(!newer(&old, &target));
        target.date = "2025-01-01T01:00:00Z".into();
        assert!(newer(&old, &target));
        target.stable = false;
        assert!(!newer(&old, &target));
    }

    #[test]
    fn replace_checks_original_and_preserves_disabled_state() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let lib = Library::open(temp.path())?;
        let id = super::super::tests::instance(&lib)?;
        let folder = content_folder(&lib, id, ContentKind::Mod, true)?.unwrap();
        let old = current("file.jar.disabled");
        let original = folder.join(&old.file_name);
        let cache = temp.path().join("new");
        fs::write(&cache, b"new")?;
        let mut downloads = [(
            Download {
                date: "2024-01-01T00:00:00Z".into(),
                source: old.source,
                kind: old.kind,
                project: old.project.clone(),
                version: "v2".into(),
                name: "other.jar".into(),
                card: ProjectCard::default(),
                sha512: None,
                artifact: Artifact {
                    size: 3,
                    sha1: format!("{:x}", Sha1::digest(b"new")),
                    url: String::new(),
                },
                required: vec![],
                optional: vec![],
                conflicts: vec![],
            },
            cache,
        )];
        let changes = HashMap::from([(old.key(), old)]);
        fs::write(&original, b"changed")?;
        assert!(publish_changes(&lib, id, &downloads, &changes).is_err());
        assert_eq!(fs::read(&original)?, b"changed");
        fs::write(&original, b"old")?;
        fs::write(folder.join("other.jar"), b"manual")?;
        assert!(publish_changes(&lib, id, &downloads, &changes).is_err());
        assert_eq!(fs::read(&original)?, b"old");
        assert_eq!(fs::read(folder.join("other.jar"))?, b"manual");
        downloads[0].0.name = "file.jar".into();
        // Force the final write to fail after the replacement has been staged.
        let index = lib.game_dir(id)?.parent().unwrap().join("content.json");
        fs::write(&index, b"{}")?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let _busy = File::options().read(true).share_mode(1).open(&index)?;
            assert!(publish_changes(&lib, id, &downloads, &changes).is_err());
            assert_eq!(fs::read(&original)?, b"old");
            assert_eq!(fs::read(&index)?, b"{}");
        }
        publish_changes(&lib, id, &downloads, &changes)?;
        assert_eq!(fs::read(&original)?, b"new");
        assert!(!folder.join("file.jar").exists());
        let saved = read_index(index.parent().unwrap())?;
        assert!(matches!(
            saved.values().next(),
            Some(InstalledFile::Pinned { hold: true, .. })
        ));

        let (_, digest) = sharing::fingerprint(&original, io::sink(), sharing::MAX_FILE)?;
        let name = "file.jar";
        assert!(mod_update_excluded(
            lib.state()?.instance(id)?,
            name,
            &digest,
            true
        ));
        set_mod_update_excluded(&lib, id, "file.jar.disabled", false)?;
        assert!(!mod_update_excluded(
            lib.state()?.instance(id)?,
            name,
            &digest,
            true
        ));
        set_mod_update_excluded(&lib, id, "file.jar.disabled", true)?;
        assert!(mod_update_excluded(
            lib.state()?.instance(id)?,
            name,
            &digest,
            false
        ));
        Ok(())
    }

    #[test]
    #[ignore = "downloads public Modrinth resource and shader packs"]
    fn modrinth_pack_updates_keep_local_selection() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let lib = Library::open(temp.path())?;
        let id = super::super::tests::instance(&lib)?;
        let mut originals = Vec::new();
        for (kind, project, version) in [
            (ContentKind::Resourcepack, "fast-better-grass", "J3ILsuJi"),
            (ContentKind::Shader, "makeup-ultra-fast-shaders", "vXV151ey"),
        ] {
            let files =
                install_with_version(&lib, id, Source::Modrinth, kind, project, Some(version))?;
            let path = lib
                .game_dir(id)?
                .join(kind.folder())
                .join(&files.installed[0]);
            originals.push((path.clone(), fs::read(path)?));
        }
        let report = check(&lib, id)?;
        assert_eq!(report.updates.len(), 2, "{:?}", report.warnings);
        apply(
            &lib,
            id,
            report
                .updates
                .into_iter()
                .map(|u| Selection {
                    current: u.current,
                    version: u.target.id,
                })
                .collect(),
        )?;
        for (path, bytes) in originals {
            assert!(fs::read(path)? != bytes);
        }
        let report = check(&lib, id)?;
        assert!(report.updates.is_empty() && report.warnings.is_empty() && report.unknown == 0);
        Ok(())
    }

    #[test]
    #[ignore = "uses public Modrinth projects in an isolated library"]
    fn modrinth_update_and_rollback() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let lib = Library::open(temp.path())?;
        let id = super::super::tests::instance(&lib)?;
        let kind = ContentKind::Mod;
        let old = "FRXt5xaI";
        let initial = install_with_version(&lib, id, Source::Modrinth, kind, "sodium", Some(old))?;
        let disabled = crate::mods::toggle_file(&lib, id, kind, &initial.installed[0], false)?;
        let report = check(&lib, id)?;
        let update = report
            .updates
            .into_iter()
            .find(|u| u.current.version == old)
            .with_context(|| format!("Нет обновления Sodium: {:?}", report.warnings))?;
        apply(
            &lib,
            id,
            vec![Selection {
                current: update.current,
                version: update.target.id,
            }],
        )?;
        let files = list_files(&lib, id, kind)?;
        assert_eq!(files.len(), 1);
        assert!(!files[0].enabled);
        assert_ne!(files[0].file_name, disabled.file_name);
        let versions = history(&lib, id, &files[0].file_name)?;
        assert!(versions.versions.iter().any(|v| v.id == old));
        apply(
            &lib,
            id,
            vec![Selection {
                current: versions.current,
                version: old.into(),
            }],
        )?;
        let files = list_files(&lib, id, kind)?;
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].file_name, disabled.file_name);
        Ok(())
    }
}
