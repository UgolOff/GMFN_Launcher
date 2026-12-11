use super::*;

// Loaders may inspect subdirectories of mods. Never silently approve a JAR we did not enumerate.
pub(super) fn active_files(
    lib: &Library,
    id: Uuid,
    kind: ContentKind,
) -> Result<Vec<(String, PathBuf)>> {
    let Some(root) = content_folder(lib, id, kind, false)? else {
        return Ok(vec![]);
    };
    let mut files = Vec::new();
    let mut dirs = vec![root.clone()];
    while let Some(dir) = dirs.pop() {
        for item in fs::read_dir(&dir)? {
            let item = item?;
            let ty = item.file_type()?;
            let path = item.path();
            ensure!(
                !ty.is_symlink(),
                "Ссылка в папке дополнений: {}",
                path.display()
            );
            if ty.is_dir() {
                ensure!(
                    kind == ContentKind::Mod,
                    "Для обмена упакуйте папку {} в ZIP",
                    path.display()
                );
                // Junctions can be reported as directories on Windows.
                ensure!(
                    path.canonicalize()? == path,
                    "Папка дополнений перенаправлена: {}",
                    path.display()
                );
                dirs.push(path);
                continue;
            }
            let ext = if kind == ContentKind::Mod {
                "jar"
            } else {
                "zip"
            };
            if kind == ContentKind::Mod
                && path.extension().is_some_and(|v| {
                    ["zip", "litemod", "class"]
                        .iter()
                        .any(|e| v.eq_ignore_ascii_case(e))
                })
            {
                anyhow::bail!(
                    "Неподдерживаемый формат мода: {}. Переместите его из папки mods для запуска",
                    path.display()
                );
            }
            if !path
                .extension()
                .is_some_and(|v| v.eq_ignore_ascii_case(ext))
            {
                continue;
            }
            let name = item
                .file_name()
                .into_string()
                .map_err(|_| anyhow::anyhow!("Некорректная кодировка имени дополнения"))?;
            ensure!(
                ty.is_file() && dir == root && kind.status(&name) == Some(true),
                "Для проверки поместите обычный файл {} непосредственно в {}",
                path.display(),
                kind.folder()
            );
            files.push((name, path));
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(files)
}

pub(super) fn trusted(folder: &Path) -> Result<BTreeSet<String>> {
    let path = folder.join("trusted-mods.json");
    if !path.try_exists()? {
        return Ok(BTreeSet::new());
    }
    Ok(serde_json::from_reader(File::open(path)?)?)
}

#[derive(Serialize)]
pub struct ModReview {
    name: String,
    sha512: String,
    catalog: Option<Pin>,
    trusted: bool,
    changed: bool,
}

fn scan(lib: &Library, id: Uuid, folder: &Path, lookup: bool) -> Result<Vec<ModReview>> {
    let paths = active_files(lib, id, ContentKind::Mod)?;
    if paths.is_empty() {
        return Ok(vec![]);
    }
    let state = lib.state()?;
    let instance = state.instance(id)?;
    let mut index = read_index(folder)?;
    let trusted = trusted(folder)?;
    let mut changed = false;
    let mut mods = Vec::new();
    for (name, path) in paths {
        let (size, sha512) = fingerprint(&path, io::sink(), MAX_FILE)?;
        let kind = ContentKind::Mod;
        let mut origin = recorded(&index, kind, &name, &sha512);
        if lookup && matches!(origin, Origin::Local) {
            let entry = SharedFile {
                name: name.clone(),
                size,
                sha512: sha512.clone(),
                kind,
                pin: None,
            };
            origin = identify(lib, instance, &index, &entry, &path).unwrap_or(Origin::Local);
            if let Origin::Catalog(canonical, pin) = &origin {
                index.insert(
                    content_key(pin.source, kind, &pin.project),
                    InstalledFile::Pinned {
                        name: canonical.clone(),
                        version: pin.version.clone(),
                        sha512: sha512.clone(),
                        card: None,
                    },
                );
                changed = true;
            }
        }
        let modified = matches!(origin, Origin::Changed);
        let catalog = match origin {
            Origin::Catalog(_, pin) => Some(pin),
            _ => None,
        };
        mods.push(ModReview {
            name,
            trusted: trusted.contains(&sha512),
            sha512,
            catalog,
            changed: modified,
        });
    }
    if changed {
        replace_file(&folder.join("content.json"), |f| {
            Ok(serde_json::to_writer(f, &index)?)
        })?;
    }
    Ok(mods)
}

pub fn review_mods(lib: &Library, id: Uuid) -> Result<Vec<ModReview>> {
    let (folder, _lock) = lib.lock_instance(id)?;
    scan(lib, id, &folder, true)
}

pub fn trust_mod(lib: &Library, id: Uuid, name: &str, sha512: &str) -> Result<()> {
    let (folder, _lock) = lib.lock_instance(id)?;
    ensure!(
        ContentKind::Mod.status(name) == Some(true),
        "Недопустимое имя мода"
    );
    let path = content_folder(lib, id, ContentKind::Mod, false)?
        .context("Нет папки модов")?
        .join(name);
    ensure!(
        fingerprint(&path, io::sink(), MAX_FILE)?.1 == sha512,
        "Мод изменился после проверки: {name}"
    );
    let mut hashes = trusted(&folder)?;
    hashes.insert(sha512.to_owned());
    replace_file(&folder.join("trusted-mods.json"), |f| {
        Ok(serde_json::to_writer(f, &hashes)?)
    })
}

pub(crate) fn check_before_launch(lib: &Library, id: Uuid, locked_folder: &Path) -> Result<()> {
    for file in scan(lib, id, locked_folder, false)? {
        ensure!(
            file.catalog.is_some() || file.trusted,
            "Непроверенный или изменённый мод: {}. Откройте «Проверить моды» в меню сборки или отключите файл.",
            file.name
        );
    }
    Ok(())
}
