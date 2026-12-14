use super::*;
use crate::loaders::LoaderKind;
use flate2::{Compression, write::ZlibEncoder};
use sha2::Sha256;

// Prefixes select candidates. Only the commitment to the ordered, full SHA-512s proves a match.
pub(super) const HINT_LEN: usize = 16;

fn files_hash<'a>(digests: impl Iterator<Item = &'a str>) -> String {
    let mut hash = Sha256::new();
    for hex in digests {
        hash.update(hex.as_bytes());
    }
    URL_SAFE_NO_PAD.encode(hash.finalize())
}

pub(super) fn verify_files(expected: &str, hashes: &[String]) -> Result<()> {
    ensure!(
        files_hash(hashes.iter().map(String::as_str)) == expected,
        "Контрольная сумма сборки не совпадает: содержимое файлов отличается от исходного"
    );
    Ok(())
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Origin {
    Pinned(Source, String, String),
    Local(String),
}

type FileRow = (ContentKind, String, u64, Origin);

// Tagged names, size deltas, projects/local hashes, tagged versions. Group like fields for DEFLATE.
// '|' cannot occur in a validated filename, ID or digest.
#[derive(Serialize, Deserialize)]
struct Columns(String, Vec<i64>, String, String);

impl Columns {
    fn from_rows(rows: &[FileRow]) -> Self {
        let mut names = Vec::new();
        let mut size_deltas = Vec::new();
        let mut previous_size = 0;
        let mut selectors = Vec::new();
        let mut versions = Vec::new();
        for (kind, name, size, origin) in rows {
            let kind = match kind {
                ContentKind::Mod => 'm',
                ContentKind::Shader => 's',
                ContentKind::Resourcepack => 'r',
            };
            names.push(format!("{kind}{name}"));
            let size = *size as i64; // Pack::validate bounds each file at 4 GiB.
            size_deltas.push(size - previous_size);
            previous_size = size;
            match origin {
                Origin::Pinned(source, project, version) => {
                    let source = match source {
                        Source::Modrinth => 'm',
                        Source::Curseforge => 'c',
                    };
                    selectors.push(project.as_str());
                    versions.push(format!("{source}{version}"));
                }
                Origin::Local(hash) => {
                    selectors.push(hash.as_str());
                    versions.push(String::new());
                }
            }
        }
        Self(
            names.join("|"),
            size_deltas,
            selectors.join("|"),
            versions.join("|"),
        )
    }

    fn into_rows(self) -> Result<Vec<FileRow>> {
        let Self(names, size_deltas, selectors, versions) = self;
        let count = size_deltas.len();
        ensure!(
            (1..=MAX_FILES).contains(&count),
            "Некорректное число дополнений"
        );
        let [names, selectors, versions] = [&names, &selectors, &versions]
            .map(|column| column.splitn(count + 1, '|').collect::<Vec<_>>());
        ensure!(
            [names.len(), selectors.len(), versions.len()] == [count; 3],
            "Столбцы манифеста имеют разную длину"
        );
        let mut size = 0_u64;
        size_deltas
            .into_iter()
            .enumerate()
            .map(|(i, delta)| {
                size = size
                    .checked_add_signed(delta)
                    .filter(|size| (1..=MAX_FILE).contains(size))
                    .context("Некорректный размер дополнения")?;
                let (tag, name) = names[i]
                    .split_at_checked(1)
                    .context("Нет типа дополнения")?;
                let kind = match tag {
                    "m" => ContentKind::Mod,
                    "s" => ContentKind::Shader,
                    "r" => ContentKind::Resourcepack,
                    _ => bail!("Неизвестный тип дополнения"),
                };
                let selector = selectors[i].to_owned();
                let origin = if versions[i].is_empty() {
                    Origin::Local(selector)
                } else {
                    let (tag, version) = versions[i]
                        .split_at_checked(1)
                        .context("Нет источника дополнения")?;
                    let source = match tag {
                        "m" => Source::Modrinth,
                        "c" => Source::Curseforge,
                        _ => bail!("Неизвестный источник дополнения"),
                    };
                    Origin::Pinned(source, selector, version.to_owned())
                };
                Ok((kind, name.to_owned(), size, origin))
            })
            .collect()
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    #[serde(rename = "v")]
    minecraft: String,
    #[serde(rename = "n", skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(rename = "l", skip_serializing_if = "Option::is_none")]
    loader: Option<(LoaderKind, String)>,
    #[serde(rename = "f", default, skip_serializing_if = "Vec::is_empty")]
    files: Vec<FileRow>,
    #[serde(rename = "h", skip_serializing_if = "Option::is_none")]
    files_hash: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct ShortManifest(
    String,
    #[serde(default)] Option<String>,
    #[serde(default)] Option<(LoaderKind, String)>,
    #[serde(default, skip_serializing_if = "Option::is_none")] Option<(String, Columns)>,
);

fn manifest(pack: Pack) -> Manifest {
    let mut seen = HashSet::new();
    let mut repeated = HashSet::new();
    for file in pack.files.iter().filter(|file| file.pin.is_none()) {
        let hint = &file.hash.selector()[..HINT_LEN];
        if !seen.insert(hint) {
            repeated.insert(hint.to_owned());
        }
    }
    let files_hash = pack.files_hash.or_else(|| {
        (!pack.files.is_empty())
            .then(|| files_hash(pack.files.iter().map(|file| file.hash.selector())))
    });
    let files = pack
        .files
        .into_iter()
        .map(|file| {
            // Keep full hashes if two candidates would be indistinguishable on the receiving PC.
            let origin = if let Some(pin) = file.pin {
                Origin::Pinned(pin.source, pin.project, pin.version)
            } else {
                let hex = file.hash.selector();
                let hint = &hex[..HINT_LEN];
                Origin::Local(if repeated.contains(hint) { hex } else { hint }.to_owned())
            };
            (file.kind, file.name, file.size, origin)
        })
        .collect();
    Manifest {
        name: (pack.name != pack.minecraft).then_some(pack.name),
        minecraft: pack.minecraft,
        loader: pack.loader.map(|loader| (loader.kind, loader.version)),
        files,
        files_hash,
    }
}

fn compressed(value: &impl Serialize) -> Result<Vec<u8>> {
    compress(&serde_json::to_vec(value)?)
}

pub(super) fn compress(bytes: &[u8]) -> Result<Vec<u8>> {
    ensure!(bytes.len() <= MAX_JSON, "Манифест слишком велик");
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::best());
    encoder.write_all(bytes)?;
    Ok(encoder.finish()?)
}

#[cfg(test)]
pub(super) fn row_link(pack: Pack) -> Result<String> {
    Ok(format!(
        "{PREFIX}{}",
        URL_SAFE_NO_PAD.encode(compressed(&manifest(pack))?)
    ))
}

pub(super) fn encode(pack: Pack, selectors: Option<&HashMap<String, String>>) -> Result<Vec<u8>> {
    let manifest = manifest(pack);
    let mut best = compressed(&manifest)?;
    if let (Some(selectors), Some(hash)) = (selectors, &manifest.files_hash)
        && manifest
            .files
            .iter()
            .any(|row| matches!(row.3, Origin::Pinned(..)))
    {
        let records = manifest
            .files
            .iter()
            .map(|(kind, name, size, origin)| match origin {
                Origin::Pinned(source, _, version) => {
                    ids::Record::catalog(*kind, *source, version, selectors.get(version))
                }
                Origin::Local(hash) => {
                    ids::Record::Local(ids::kind_tag(*kind), name.clone(), *size, hash.clone())
                }
            })
            .collect();
        if let Some(candidate) = ids::Manifest::try_encode(
            &manifest.minecraft,
            manifest.name.as_deref(),
            manifest.loader.as_ref(),
            hash,
            records,
        )? && candidate.len() < best.len()
        {
            best = candidate;
        }
    }
    let candidate = if manifest.files.is_empty() && manifest.loader.is_none() {
        let mut header = vec![manifest.minecraft];
        header.extend(manifest.name);
        compressed(&header)?
    } else {
        let table = manifest
            .files_hash
            .map(|hash| (hash, Columns::from_rows(&manifest.files)));
        compressed(&ShortManifest(
            manifest.minecraft,
            manifest.name,
            manifest.loader,
            table,
        ))?
    };
    Ok(if candidate.len() < best.len() {
        candidate
    } else {
        best
    })
}

pub(super) fn decode(bytes: &[u8]) -> Result<Pack> {
    let manifest: Manifest = if bytes.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'[') {
        let ShortManifest(minecraft, name, loader, table) = serde_json::from_slice(bytes)?;
        let (files, files_hash) = match table {
            Some((hash, columns)) => (columns.into_rows()?, Some(hash)),
            None => (Vec::new(), None),
        };
        Manifest {
            minecraft,
            name,
            loader,
            files,
            files_hash,
        }
    } else {
        serde_json::from_slice(bytes)?
    };
    ensure!(
        manifest.files.is_empty() == manifest.files_hash.is_none(),
        "Некорректная контрольная сумма сборки"
    );
    let files = manifest
        .files
        .into_iter()
        .map(|(kind, name, size, origin)| {
            let (hash, pin) = match origin {
                Origin::Pinned(source, project, version) => (
                    FileHash::Catalog,
                    Some(Pin {
                        source,
                        project,
                        version,
                    }),
                ),
                Origin::Local(hex) if hex.len() == HINT_LEN => (FileHash::Prefix(hex), None),
                Origin::Local(hex) => (FileHash::Full(hex), None),
            };
            SharedFile {
                kind,
                name,
                size,
                hash,
                pin,
            }
        })
        .collect();
    Ok(Pack {
        name: manifest.name.unwrap_or_else(|| manifest.minecraft.clone()),
        minecraft: manifest.minecraft,
        loader: manifest
            .loader
            .map(|(kind, version)| Loader { kind, version }),
        files,
        files_hash: manifest.files_hash,
    })
}
