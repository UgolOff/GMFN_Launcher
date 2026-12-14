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

pub(crate) fn copy_entry(source: &Path, target: &Path, _link_root: Option<&Path>) -> Result<()> {
    let metadata = source.symlink_metadata()?;
    #[cfg(unix)]
    if metadata.is_symlink() {
        let root = _link_root
            .with_context(|| format!("Нельзя скопировать ссылку: {}", source.display()))?;
        let link = fs::read_link(source)?;
        ensure!(
            link.is_relative() && source.canonicalize()?.starts_with(root),
            "Ссылка ведёт за пределы библиотеки: {}",
            source.display()
        );
        return Ok(std::os::unix::fs::symlink(link, target)?);
    }
    ensure_unlinked(source, &metadata)?;
    if metadata.is_dir() {
        fs::create_dir(target)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            copy_entry(&entry.path(), &target.join(entry.file_name()), _link_root)?;
        }
    } else {
        ensure!(
            metadata.is_file(),
            "Нельзя скопировать {}",
            source.display()
        );
        fs::copy(source, target)
            .with_context(|| format!("Не удалось скопировать {}", source.display()))?;
    }
    Ok(())
}

pub(crate) fn ensure_unlinked(path: &Path, metadata: &fs::Metadata) -> Result<()> {
    let linked = metadata.is_symlink();
    #[cfg(windows)]
    let linked = {
        use std::os::windows::fs::MetadataExt;
        linked || metadata.file_attributes() & 0x400 != 0
    };
    ensure!(
        !linked,
        "Нельзя скопировать ссылку или точку подключения: {}",
        path.display()
    );
    Ok(())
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
