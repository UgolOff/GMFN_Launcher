use crate::catalog::{Artifact, Mojang, VersionDetails, fetch_verified, is_sha1};
use crate::launch::LaunchProgress;
use crate::manifest::{LibraryFile, NamedArtifact, Platform};
use crate::storage::relative;
use anyhow::{Context, Result, ensure};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{self, BufReader};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(crate) type Report<'a> = dyn Fn(LaunchProgress) + Sync + 'a;

pub(crate) fn batch<T: Sync>(
    stage: &'static str,
    items: &[T],
    report: &Report<'_>,
    work: impl Fn(&T) -> Result<()> + Sync,
) -> Result<()> {
    let total = items.len();
    let finished = AtomicUsize::new(0);
    report(LaunchProgress::new(stage, 0, total as u64));
    items.par_iter().try_for_each(|item| {
        work(item)?;
        let n = finished.fetch_add(1, Ordering::Relaxed) + 1;
        if n == total || n.is_multiple_of((total / 100).max(1)) {
            report(LaunchProgress::new(stage, n as u64, total as u64));
        }
        Ok(())
    })
}

pub(crate) struct Assets {
    pub root: PathBuf,
    pub legacy: PathBuf,
    pub index_name: String,
}

impl Assets {
    pub(crate) fn open_object(&self, name: &str) -> Result<Option<File>> {
        let path = self
            .root
            .join("indexes")
            .join(format!("{}.json", self.index_name));
        let index: AssetIndex = serde_json::from_reader(BufReader::new(File::open(path)?))?;
        index
            .objects
            .get(name)
            .map(|asset| Ok(File::open(asset.object_path(&self.root)?)?))
            .transpose()
    }
}

#[derive(Deserialize)]
struct AssetIndex {
    #[serde(default, rename = "virtual")]
    virtual_files: bool,
    #[serde(default)]
    map_to_resources: bool,
    objects: BTreeMap<String, Asset>,
}

#[derive(Deserialize)]
struct Asset {
    hash: String,
    size: u64,
}

// Only non-executable Mojang asset objects use this shortcut. JARs and other launch inputs are hashed.
#[derive(Serialize, Deserialize, PartialEq, Eq, Clone, Copy)]
struct AssetStamp {
    size: u64,
    modified: std::time::SystemTime,
    created: Option<std::time::SystemTime>,
}

fn asset_stamp(path: &Path) -> Option<AssetStamp> {
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    Some(AssetStamp {
        size: meta.len(),
        modified: meta.modified().ok()?,
        created: meta.created().ok(),
    })
}

impl Asset {
    fn object_path(&self, root: &Path) -> Result<PathBuf> {
        ensure!(is_sha1(&self.hash), "Некорректный SHA-1 ресурса");
        Ok(root.join("objects").join(&self.hash[..2]).join(&self.hash))
    }
}

impl Mojang {
    pub(crate) fn assets(
        &self,
        index: &NamedArtifact,
        game: &Path,
        report: &Report<'_>,
    ) -> Result<Assets> {
        let root = self.cache.join("assets");
        // Mojang sometimes revises an index without changing its ID. Both versions can run at once.
        let index_name = format!("{}-{}", index.id, index.file.sha1);
        let path = root
            .join("indexes")
            .join(relative(&format!("{index_name}.json"))?);
        self.download(&index.file, &path)?;
        let receipts = root
            .join("verified")
            .join(relative(&format!("{index_name}.json"))?);
        let saved: BTreeMap<String, AssetStamp> = File::open(&receipts)
            .ok()
            .and_then(|f| serde_json::from_reader(BufReader::new(f)).ok())
            .unwrap_or_default();
        let changed = std::sync::Mutex::new(BTreeMap::new());
        let index: AssetIndex = serde_json::from_reader(BufReader::new(File::open(path)?))?;
        let mut hashes = HashSet::new();
        let objects: Vec<_> = index
            .objects
            .values()
            .filter(|asset| hashes.insert(&asset.hash))
            .collect();
        batch("Ресурсы", &objects, report, |asset| {
            let path = asset.object_path(&root)?;
            if let Some(stamp) = saved.get(&asset.hash)
                && stamp.size == asset.size
                && asset_stamp(&path).as_ref() == Some(stamp)
            {
                return Ok(());
            }
            self.download(
                &Artifact {
                    url: format!(
                        "https://resources.download.minecraft.net/{}/{}",
                        &asset.hash[..2],
                        asset.hash
                    ),
                    size: asset.size,
                    sha1: asset.hash.clone(),
                },
                &path,
            )?;
            if let Some(stamp) = asset_stamp(&path)
                && stamp.size == asset.size
            {
                changed.lock().unwrap().insert(asset.hash.clone(), stamp);
            }
            Ok(())
        })?;
        let changed = changed.into_inner().unwrap();
        if !changed.is_empty() {
            let mut stamps = saved;
            stamps.extend(changed);
            // Receipts are an optimization; a read-only cache can still launch verified files.
            let _ =
                crate::storage::replace_file(&receipts, |f| Ok(serde_json::to_writer(f, &stamps)?));
        }

        let mut legacy = root.clone();
        let mut projections = Vec::new();
        if index.map_to_resources {
            legacy = game.join("resources");
            projections.push(&legacy);
        }
        let virtual_dir = root.join("virtual").join(&index_name);
        if index.virtual_files {
            projections.push(&virtual_dir);
        }
        if !projections.is_empty() {
            let named: Vec<_> = index.objects.iter().collect();
            batch(
                "Файлы старой версии",
                &named,
                report,
                |(name, asset)| {
                    let relative = relative(name)?;
                    let object = asset.object_path(&root)?;
                    for dir in &projections {
                        // These are copies: editing game/resources must never change another instance's cache.
                        fetch_verified(
                            &dir.join(relative),
                            &asset.hash,
                            Some(asset.size),
                            || Ok(File::open(&object)?),
                            |_| {},
                        )?;
                    }
                    Ok(())
                },
            )?;
        }
        if index.virtual_files {
            legacy = virtual_dir;
        }
        Ok(Assets {
            root,
            legacy,
            index_name,
        })
    }

    pub(crate) fn libraries(
        &self,
        details: &VersionDetails,
        platform: &Platform,
        natives: &Path,
        report: &Report<'_>,
    ) -> Result<Vec<PathBuf>> {
        let root = self.cache.join("libraries");
        let mut classpath = Vec::new();
        let mut downloads = BTreeMap::new();
        let mut archives = Vec::new();
        for lib in &details.libraries {
            if !platform.allows(lib.rules.as_deref())? {
                continue;
            }
            if let Some(jar) = &lib.downloads.artifact {
                let path = root.join(relative(&jar.path)?);
                if downloads.insert(path.clone(), jar).is_none() {
                    classpath.push(path);
                }
            }
            if let Some(classifier) = lib.natives.get(platform.os) {
                let name = classifier.replace("${arch}", &usize::BITS.to_string());
                let jar = lib
                    .downloads
                    .classifiers
                    .get(&name)
                    .with_context(|| format!("{}: нет нативной библиотеки {name}", lib.name))?;
                let path = root.join(relative(&jar.path)?);
                if downloads.insert(path.clone(), jar).is_none() {
                    archives.push((path, &lib.extract.exclude));
                }
            }
        }
        let files: Vec<(PathBuf, &LibraryFile)> = downloads.into_iter().collect();
        batch("Библиотеки", &files, report, |(path, jar)| {
            self.download(&jar.file, path)
        })?;
        for (path, exclude) in archives {
            extract_natives(&path, natives, exclude)
                .with_context(|| format!("Распаковка {}", path.display()))?;
        }
        Ok(classpath)
    }
}

fn extract_natives(path: &Path, natives: &Path, exclude: &[String]) -> Result<()> {
    let mut zip = zip::ZipArchive::new(BufReader::new(File::open(path)?))?;
    for i in 0..zip.len() {
        let mut file = zip.by_index(i)?;
        if file.is_dir() || exclude.iter().any(|prefix| file.name().starts_with(prefix)) {
            continue;
        }
        let path = natives.join(relative(file.name())?);
        fs::create_dir_all(path.parent().context("Нет папки для нативной библиотеки")?)?;
        io::copy(&mut file, &mut File::create(path)?)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha1::{Digest, Sha1};
    use std::io::Write;

    #[test]
    fn legacy_resources_are_independent_and_repaired_from_cache() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mojang = Mojang::new(dir.path())?;
        let root = mojang.cache.join("assets");
        let game = dir.path().join("game");
        let asset = Asset {
            hash: format!("{:x}", Sha1::digest(b"sound")),
            size: 5,
        };
        let object = asset.object_path(&root)?;
        fs::create_dir_all(object.parent().unwrap())?;
        fs::write(&object, b"sound")?;
        let index = serde_json::to_vec(&serde_json::json!({"map_to_resources":true,"objects":{
            "sound/click.ogg":{"hash":asset.hash,"size":5}
        }}))?;
        let sha1 = format!("{:x}", Sha1::digest(&index));
        fs::create_dir_all(root.join("indexes"))?;
        fs::write(root.join(format!("indexes/pre-1.6-{sha1}.json")), &index)?;
        let descriptor = NamedArtifact {
            id: "pre-1.6".into(),
            file: Artifact {
                url: "offline".into(),
                size: index.len() as u64,
                sha1,
            },
        };
        let assets = mojang.assets(&descriptor, &game, &|_| {})?;
        assert_eq!(assets.legacy, game.join("resources"));
        let local = assets.legacy.join("sound/click.ogg");
        fs::write(&local, b"other")?;
        assert_eq!(fs::read(&object)?, b"sound");
        mojang.assets(&descriptor, &game, &|_| {})?;
        assert_eq!(fs::read(&local)?, b"sound");
        Ok(())
    }

    #[test]
    fn native_archive_honors_exclusions_and_stays_under_its_directory() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let archive = dir.path().join("natives.jar");
        let mut zip = zip::ZipWriter::new(File::create(&archive)?);
        for name in ["META-INF/example", "lib/example.dll", "../escape"] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())?;
            zip.write_all(b"example")?;
        }
        zip.finish()?;
        let natives = dir.path().join("natives");
        assert!(extract_natives(&archive, &natives, &["META-INF/".into()]).is_err());
        assert!(natives.join("lib/example.dll").is_file());
        assert!(!natives.join("META-INF").exists());
        assert!(!dir.path().join("escape").exists());
        Ok(())
    }
}
