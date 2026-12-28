use crate::library::Library;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub(crate) const DISABLED_SUFFIX: &str = ".disabled";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ContentKind {
    Mod,
    Shader,
    Resourcepack,
}

impl ContentKind {
    pub fn folder(self) -> &'static str {
        match self {
            Self::Mod => "mods",
            Self::Shader => "shaderpacks",
            Self::Resourcepack => "resourcepacks",
        }
    }

    pub(crate) fn status(self, name: &str) -> Option<bool> {
        if name.contains(['/', '\\', ':', '"', '<', '>', '|', '?', '*'])
            || name.chars().any(char::is_control)
        {
            return None;
        }
        let base = name.strip_suffix(DISABLED_SUFFIX).unwrap_or(name);
        let stem = base.split('.').next()?.trim_end().to_ascii_uppercase();
        if stem.is_empty()
            || matches!(
                stem.as_str(),
                "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
            )
            || stem
                .strip_prefix("COM")
                .or_else(|| stem.strip_prefix("LPT"))
                .is_some_and(|n| {
                    matches!(
                        n,
                        "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                    )
                })
        {
            return None;
        }
        let ext = if self == Self::Mod { "jar" } else { "zip" };
        Path::new(base)
            .extension()?
            .eq_ignore_ascii_case(ext)
            .then_some(base == name)
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModFile {
    pub file_name: String,
    pub enabled: bool,
}

pub fn list(library: &Library, id: Uuid) -> Result<Vec<ModFile>> {
    list_files(library, id, ContentKind::Mod)
}

pub fn list_files(library: &Library, id: Uuid, kind: ContentKind) -> Result<Vec<ModFile>> {
    let Some(folder) = content_folder(library, id, kind, false)? else {
        return Ok(Vec::new());
    };
    let entries = fs::read_dir(folder).context("Не удалось прочитать папку модов")?;
    let mut mods = Vec::new();
    for entry in entries {
        let entry = entry?;
        if let Ok(file_name) = entry.file_name().into_string()
            && let Some(enabled) = kind.status(&file_name)
            && entry.file_type()?.is_file()
        {
            mods.push(ModFile { file_name, enabled });
        }
    }
    mods.sort_unstable_by(|a, b| a.file_name.cmp(&b.file_name));
    Ok(mods)
}

pub fn set_enabled(library: &Library, id: Uuid, name: &str, enabled: bool) -> Result<ModFile> {
    toggle_file(library, id, ContentKind::Mod, name, enabled)
}

pub fn toggle_file(
    library: &Library,
    id: Uuid,
    kind: ContentKind,
    name: &str,
    enabled: bool,
) -> Result<ModFile> {
    let was_enabled = kind
        .status(name)
        .context("Некорректное имя файла дополнения")?;
    let (instance, _lock) = library.lock_instance(id)?;
    let mods = content_folder_in(library, &instance, kind, false)?
        .context("Папка дополнений не найдена")?;
    let file_name = match (was_enabled, enabled) {
        (true, false) => format!("{name}{DISABLED_SUFFIX}"),
        (false, true) => name.strip_suffix(DISABLED_SUFFIX).unwrap().to_owned(),
        _ => name.to_owned(),
    };
    let result = ModFile { file_name, enabled };
    let original = mods.join(name);
    let original_exists = regular_file(&original)?;
    if was_enabled == enabled {
        ensure!(original_exists, "Файл мода не найден: {name}");
        return Ok(result);
    }

    let target = mods.join(&result.file_name);
    let target_exists = regular_file(&target)?;
    if target_exists && !original_exists {
        return Ok(result); // The same change may already have completed.
    }
    ensure!(!target_exists, "Файл {} уже существует", result.file_name);
    ensure!(original_exists, "Файл мода не найден: {name}");
    rename_mod(&original, &target).with_context(|| format!("Не удалось переключить мод {name}"))?;
    Ok(result)
}

pub fn remove_file(library: &Library, id: Uuid, kind: ContentKind, name: &str) -> Result<()> {
    kind.status(name)
        .context("Некорректное имя файла дополнения")?;
    let (instance, _lock) = library.lock_instance(id)?;
    let Some(folder) = content_folder_in(library, &instance, kind, false)? else {
        return Ok(());
    };
    let path = folder.join(name);
    if regular_file(&path)? {
        fs::remove_file(path)?;
    }
    Ok(())
}

pub(crate) fn content_folder(
    library: &Library,
    id: Uuid,
    kind: ContentKind,
    create: bool,
) -> Result<Option<PathBuf>> {
    let game = library.game_dir(id)?;
    content_folder_in(library, game.parent().context("Нет папки сборки")?, kind, create)
}

/// Resolve content relative to the instance returned together with its launch lock.
/// Mutating callers must never resolve the UUID again after acquiring the lock.
pub(crate) fn content_folder_in(
    library: &Library,
    instance: &Path,
    kind: ContentKind,
    create: bool,
) -> Result<Option<PathBuf>> {
    let game = instance.join("game");
    let path = game.join(kind.folder());
    if create {
        checked_directory(library, &game)?;
        match fs::create_dir(&path) {
            Ok(()) => (),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e.into()),
        }
    }
    match path.symlink_metadata() {
        Ok(_) => (),
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    Ok(Some(checked_directory(library, &path)?))
}

pub(crate) fn checked_directory(library: &Library, path: &Path) -> Result<PathBuf> {
    let resolved = match path.canonicalize() {
        Ok(resolved) => resolved,
        Err(error) => return Err(error).context("Не удалось открыть папку модов"),
    };
    let expected = library
        .root()
        .canonicalize()?
        .join(path.strip_prefix(library.root())?);
    #[cfg(windows)]
    let inside_instance = resolved
        .as_os_str()
        .eq_ignore_ascii_case(expected.as_os_str());
    #[cfg(not(windows))]
    let inside_instance = resolved == expected;
    ensure!(
        inside_instance && resolved.is_dir(),
        "Папка дополнений должна находиться внутри сборки"
    );
    Ok(resolved)
}

pub(crate) fn regular_file(path: &Path) -> Result<bool> {
    match path.symlink_metadata() {
        Ok(metadata) => {
            ensure!(
                metadata.is_file(),
                "Это не обычный файл мода: {}",
                path.display()
            );
            Ok(true)
        }
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

#[cfg(not(windows))]
pub(crate) fn rename_mod(source: &Path, target: &Path) -> std::io::Result<()> {
    let mut path = tempfile::TempPath::try_from_path(source)?;
    // A failed move must never delete the source mod.
    path.disable_cleanup(true);
    path.persist_noclobber(target)
        .map_err(|error| error.error)?;
    if source.try_exists()? {
        return Err(std::io::Error::other(
            "Исходное имя файла всё ещё существует",
        ));
    }
    Ok(())
}

#[cfg(windows)]
pub(crate) fn rename_mod(source: &Path, target: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
    }
    let source: Vec<_> = source.as_os_str().encode_wide().chain([0]).collect();
    let target: Vec<_> = target.as_os_str().encode_wide().chain([0]).collect();
    // Both paths are NUL-terminated. Zero flags prevent replacing a file that was just added.
    if unsafe { MoveFileExW(source.as_ptr(), target.as_ptr(), 0) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}
