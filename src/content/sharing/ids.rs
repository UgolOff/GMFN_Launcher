use super::*;
use serde::de::DeserializeOwned;

// Version byte followed by a JSON array. Older GMFN payloads start with '[' or '{'.
pub(super) const TAG: u8 = 3;

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
pub(super) enum Record {
    Id(String),
    Local(char, String, u64, String),
}

pub(super) fn kind_tag(kind: ContentKind) -> char {
    match kind {
        ContentKind::Mod => 'm',
        ContentKind::Resourcepack => 'r',
        ContentKind::Shader => 's',
    }
}

fn kind(tag: char) -> Result<ContentKind> {
    match tag {
        'm' => Ok(ContentKind::Mod),
        'r' => Ok(ContentKind::Resourcepack),
        's' => Ok(ContentKind::Shader),
        _ => bail!("Неизвестный тип дополнения"),
    }
}

impl Record {
    pub(super) fn catalog(
        kind: ContentKind,
        source: Source,
        id: &str,
        hint: Option<&String>,
    ) -> Self {
        let tag = kind_tag(kind);
        let mut token = match source {
            Source::Modrinth => format!("{tag}{id}"),
            Source::Curseforge => format!("{}{id}", tag.to_ascii_uppercase()),
        };
        if source == Source::Modrinth
            && let Some(hint) = hint
        {
            token.push('~');
            token.push_str(hint);
        }
        Self::Id(token)
    }
}

struct CatalogId<'a> {
    kind: ContentKind,
    source: Source,
    version: &'a str,
    hint: &'a str,
}

impl<'a> CatalogId<'a> {
    fn parse(token: &'a str) -> Result<Self> {
        let (tag, rest) = token.split_at_checked(1).context("Нет типа дополнения")?;
        let tag = char::from(tag.as_bytes()[0]);
        let kind = kind(tag.to_ascii_lowercase())?;
        let (version, hint) = rest.split_once('~').unwrap_or((rest, ""));
        identifier(version)?;
        let source = if tag.is_ascii_uppercase() {
            ensure!(
                version
                    .parse::<u64>()
                    .is_ok_and(|n| n > 0 && n.to_string() == version)
                    && !rest.contains('~'),
                "Некорректный ID файла CurseForge"
            );
            Source::Curseforge
        } else {
            ensure!(
                !rest.contains('~')
                    || ((1..=128).contains(&hint.len())
                        && hint
                            .bytes()
                            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())),
                "Некорректный селектор SHA-512"
            );
            Source::Modrinth
        };
        Ok(Self {
            kind,
            source,
            version,
            hint,
        })
    }

    fn resolve(self, catalogs: &CatalogFiles) -> Result<SharedFile> {
        let (project, name, size, hash) = match self.source {
            Source::Modrinth => {
                let version = catalogs
                    .0
                    .get(self.version)
                    .with_context(|| format!("Версия Modrinth {} недоступна", self.version))?;
                let mut matches = version.files.iter().filter(|f| {
                    self.kind.status(&f.filename) == Some(true)
                        && f.hashes.sha512.to_ascii_lowercase().starts_with(self.hint)
                });
                let file = matches
                    .next()
                    .with_context(|| format!("В версии {} нет указанного файла", self.version))?;
                ensure!(
                    matches.next().is_none(),
                    "Неоднозначный файл версии {}. Попросите обновить ссылку",
                    self.version
                );
                (
                    version.project_id.clone(),
                    file.filename.clone(),
                    file.size,
                    FileHash::Full(file.hashes.sha512.to_ascii_lowercase()),
                )
            }
            Source::Curseforge => {
                let file = catalogs
                    .1
                    .get(&self.version.parse()?)
                    .with_context(|| format!("Файл CurseForge {} недоступен", self.version))?;
                ensure!(
                    file.is_available && file.is_server_pack != Some(true),
                    "Файл CurseForge {} недоступен клиенту",
                    self.version
                );
                (
                    file.mod_id.to_string(),
                    file.file_name.clone(),
                    file.file_length,
                    FileHash::Catalog,
                )
            }
        };
        Ok(SharedFile {
            kind: self.kind,
            name,
            size,
            hash,
            pin: Some(Pin {
                source: self.source,
                project,
                version: self.version.into(),
            }),
        })
    }
}

#[derive(Deserialize)]
pub(super) struct Manifest(
    String,
    Option<String>,
    Option<(u8, String)>,
    String,
    Vec<Record>,
);

type CatalogFiles = (HashMap<String, MrVersion>, HashMap<u64, CurseFile>);

impl Manifest {
    pub(super) fn try_encode(
        mc: &str,
        name: Option<&str>,
        loader: Option<&(LoaderKind, String)>,
        hash: &str,
        records: Vec<Record>,
    ) -> Result<Option<Vec<u8>>> {
        let mut seen = BTreeSet::new();
        for record in &records {
            if let Record::Id(token) = record {
                let Ok(pin) = CatalogId::parse(token) else {
                    return Ok(None);
                };
                if !seen.insert((pin.source, pin.version)) {
                    return Ok(None);
                }
            }
        }
        let loader = loader.map(|(kind, version)| (kind.curse_id(), version));
        let mut bytes = vec![TAG];
        serde_json::to_writer(&mut bytes, &(mc, name, loader, hash, records))?;
        compact::compress(&bytes).map(Some)
    }

    pub(super) fn resolve(
        self,
        fetch: impl FnOnce(&[&str], &[u64]) -> Result<CatalogFiles>,
    ) -> Result<Pack> {
        let Self(minecraft, name, loader, checksum, records) = self;
        ensure!(
            (1..=MAX_FILES).contains(&records.len()),
            "Некорректное число дополнений"
        );
        ensure!(
            checksum.len() == 43
                && URL_SAFE_NO_PAD
                    .decode(&checksum)
                    .is_ok_and(|v| v.len() == 32),
            "Некорректная контрольная сумма сборки"
        );
        let loader = loader
            .map(|(tag, version)| {
                let kind = [
                    LoaderKind::Fabric,
                    LoaderKind::Forge,
                    LoaderKind::Neoforge,
                    LoaderKind::Quilt,
                ]
                .into_iter()
                .find(|k| k.curse_id() == tag)
                .context("Неизвестный загрузчик")?;
                Ok::<_, anyhow::Error>(Loader { kind, version })
            })
            .transpose()?;
        let mut pack = Pack {
            name: name.unwrap_or_else(|| minecraft.clone()),
            minecraft,
            loader,
            files: Vec::new(),
            files_hash: None,
        };
        let mut mr = Vec::new();
        let mut cf = Vec::new();
        let mut pins = Vec::new();
        for (i, record) in records.iter().enumerate() {
            match record {
                Record::Id(token) => {
                    let pin = CatalogId::parse(token)?;
                    ensure!(
                        pin.kind != ContentKind::Mod || pack.loader.is_some(),
                        "Для модов нужен загрузчик"
                    );
                    match pin.source {
                        Source::Modrinth => mr.push(pin.version),
                        Source::Curseforge => cf.push(pin.version.parse()?),
                    }
                    pins.push((i, pin));
                }
                Record::Local(tag, name, size, hex) => {
                    let hash = if hex.len() == compact::HINT_LEN {
                        FileHash::Prefix(hex.clone())
                    } else {
                        FileHash::Full(hex.clone())
                    };
                    pack.files.push(SharedFile {
                        kind: kind(*tag)?,
                        name: name.clone(),
                        size: *size,
                        hash,
                        pin: None,
                    });
                }
            }
        }
        // Validate untrusted names, IDs and local sizes before contacting either service.
        if !pack.files.is_empty() {
            pack.files_hash = Some(checksum.clone());
        }
        pack.validate()?;
        ensure!(
            mr.iter().collect::<HashSet<_>>().len() == mr.len()
                && cf.iter().collect::<HashSet<_>>().len() == cf.len(),
            "Повторный ID файла в ссылке"
        );
        let catalogs = fetch(&mr, &cf)?;
        for (i, pin) in pins {
            pack.files.insert(i, pin.resolve(&catalogs)?);
        }
        pack.files_hash = Some(checksum);
        pack.validate()?;
        Ok(pack)
    }
}

fn mr_many<T: DeserializeOwned>(client: &Client, endpoint: &str, ids: &[&str]) -> Result<Vec<T>> {
    let mut result = Vec::new();
    for chunk in ids.chunks(32) {
        let page: Vec<T> = json(
            client
                .get(format!("{MODRINTH}/{endpoint}"))
                .query(&[("ids", serde_json::to_string(chunk)?)]),
        )?;
        ensure!(page.len() <= chunk.len(), "Неожиданный ответ Modrinth");
        result.extend(page);
    }
    Ok(result)
}

pub(super) fn catalog_files(
    lib: Option<&Library>,
    mr: &[&str],
    cf: &[u64],
) -> Result<CatalogFiles> {
    let client = remote::client()?;
    let versions = mr_many::<MrVersion>(&client, "versions", mr)
        .context("Не удалось получить версии Modrinth")?;
    let mut files = HashMap::new();
    if !cf.is_empty() {
        let key = match lib {
            Some(lib) => curse_key(lib)?,
            None => curse_key(&Library::open_configured()?)?,
        };
        for chunk in cf.chunks(50) {
            let response: CurseData<Vec<CurseFile>> = json(
                client
                    .post(format!("{CURSEFORGE}/mods/files"))
                    .header("x-api-key", &key)
                    .json(&serde_json::json!({"fileIds":chunk})),
            )
            .context("Не удалось получить файлы CurseForge")?;
            ensure!(
                response.data.len() <= chunk.len(),
                "Неожиданный ответ CurseForge"
            );
            files.extend(response.data.into_iter().map(|f| (f.id, f)));
        }
    }
    Ok((
        versions.into_iter().map(|v| (v.id.clone(), v)).collect(),
        files,
    ))
}

/// A missing catalog response leaves the file local. A filename by itself is never a match.
pub(super) fn recognize(
    instance: &Instance,
    files: &mut [SharedFile],
    pending: &[(usize, PathBuf)],
) -> Option<HashMap<String, String>> {
    let client = remote::client().ok()?;
    let known: Vec<_> = files
        .iter()
        .filter_map(|f| f.pin.as_ref())
        .filter(|p| p.source == Source::Modrinth)
        .map(|p| p.version.as_str())
        .collect();
    let mut versions: HashMap<_, _> = mr_many::<MrVersion>(&client, "versions", &known)
        .unwrap_or_default()
        .into_iter()
        .map(|v| (v.id.clone(), v))
        .collect();
    for chunk in pending.chunks(64) {
        let hashes: Vec<_> = chunk
            .iter()
            .map(|(i, _)| files[*i].hash.selector())
            .collect();
        let Ok(found) = json::<HashMap<String, MrVersion>>(
            client
                .post(format!("{MODRINTH}/version_files"))
                .json(&serde_json::json!({"algorithm":"sha512", "hashes":hashes})),
        ) else {
            continue;
        };
        let projects: BTreeSet<_> = found.values().map(|v| v.project_id.as_str()).collect();
        let projects: HashMap<_, _> = mr_many::<MrProject>(
            &client,
            "projects",
            &projects.into_iter().collect::<Vec<_>>(),
        )
        .unwrap_or_default()
        .into_iter()
        .map(|p| (p.id.clone(), p))
        .collect();
        for (i, _) in chunk {
            let entry = &mut files[*i];
            let Some(version) = found.get(entry.hash.selector()) else {
                continue;
            };
            let Some(project) = projects.get(&version.project_id) else {
                continue;
            };
            if project.client_kind().ok() != Some(entry.kind)
                || !version.game_versions.contains(&instance.version_id)
            {
                continue;
            }
            if entry.kind == ContentKind::Mod
                && !instance.loader.as_ref().is_some_and(|l| {
                    version.loaders.iter().any(|tag| {
                        tag == l.kind.slug() || (l.kind == LoaderKind::Quilt && tag == "fabric")
                    })
                })
            {
                continue;
            }
            if let Some(file) = version.files.iter().find(|f| {
                entry.kind.status(&f.filename) == Some(true)
                    && f.size == entry.size
                    && entry.hash.matches(&f.hashes.sha512)
            }) {
                entry.name.clone_from(&file.filename);
                entry.pin = Some(Pin {
                    source: Source::Modrinth,
                    project: version.project_id.clone(),
                    version: version.id.clone(),
                });
            }
        }
        versions.extend(found.into_values().map(|v| (v.id.clone(), v)));
    }
    let mut hints = HashMap::new();
    for entry in files {
        let Some(pin) = &entry.pin else { continue };
        if pin.source != Source::Modrinth {
            continue;
        }
        let hash = entry.hash.selector();
        let hint = match versions.get(&pin.version) {
            Some(version) => file_hint(entry, version)?,
            None => &hash[..compact::HINT_LEN],
        };
        if !hint.is_empty() {
            hints.insert(pin.version.clone(), hint.to_owned());
        }
    }
    Some(hints)
}

// Use the offline name-based format if even a full digest cannot distinguish two catalog names.
pub(super) fn file_hint<'a>(entry: &'a SharedFile, version: &MrVersion) -> Option<&'a str> {
    let hash = entry.hash.selector();
    let mut matched = false;
    let mut length = 0;
    for file in version
        .files
        .iter()
        .filter(|f| entry.kind.status(&f.filename) == Some(true))
    {
        if file.filename == entry.name
            && file.size == entry.size
            && entry.hash.matches(&file.hashes.sha512)
            && !matched
        {
            matched = true;
        } else {
            let shared = hash
                .bytes()
                .zip(file.hashes.sha512.bytes())
                .take_while(|(a, b)| a.eq_ignore_ascii_case(b))
                .count();
            length = length.max(4.max(shared + 1));
        }
    }
    matched.then(|| hash.get(..length)).flatten()
}
