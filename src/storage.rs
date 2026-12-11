use anyhow::{Context, Result, ensure};
use std::fs::{self, File};
use std::path::Path;
use tempfile::NamedTempFile;

/// Manifest paths use forward slashes on every platform, including inside ZIPs.
pub(crate) fn relative(name: &str) -> Result<&Path> {
    ensure!(
        !name.contains(['\\', ':', '\0'])
            && name.split('/').all(|part| !matches!(part, "" | "." | "..")),
        "Некорректный относительный путь в манифесте: {name}"
    );
    Ok(Path::new(name))
}

pub(crate) fn lock_file(path: &Path) -> Result<File> {
    Ok(File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?)
}

pub(crate) fn lock_instance(folder: &Path) -> Result<File> {
    let lock = lock_file(&folder.join("launch.lock"))?;
    lock.try_lock()
        .context("Эта сборка уже запускается или открыта в Minecraft")?;
    Ok(lock)
}

/// Publish only a finished file. Keeping the temporary file in the same directory
/// also makes replacement atomic on Windows and across different data drives.
pub(crate) fn replace_file<T>(
    path: &Path,
    write: impl FnOnce(&mut File) -> Result<T>,
) -> Result<T> {
    let parent = path.parent().context("У файла нет родительской папки")?;
    fs::create_dir_all(parent)?;
    let mut temp = NamedTempFile::new_in(parent)?;
    let result = write(temp.as_file_mut())?;
    temp.as_file().sync_all()?;
    temp.persist(path)
        .with_context(|| format!("Не удалось сохранить {}", path.display()))?;
    Ok(result)
}
