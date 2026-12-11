use super::Library;
use crate::storage::{lock_file, replace_file};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const LOCATION: &str = "data-directory.json";
const LOCK: &str = "data-directory.lock";

#[derive(Default, Deserialize, Serialize)]
struct Directories {
    active: Option<PathBuf>,
    // Only copies made by this launcher share its keyring scope.
    copies: Vec<PathBuf>,
}

impl Directories {
    fn read(home: &Path) -> Result<Self> {
        match File::open(home.join(LOCATION)) {
            Ok(file) => {
                serde_json::from_reader(file).context("Не удалось прочитать путь к библиотеке")
            }
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }

    fn active<'a>(&'a self, home: &'a Path) -> &'a Path {
        self.active.as_deref().unwrap_or(home)
    }
}

fn default_home() -> Result<PathBuf> {
    Ok(dirs::data_local_dir()
        .context("Не найдена папка данных пользователя")?
        .join("GMFNLauncher"))
}

fn configured_home() -> Result<PathBuf> {
    match std::env::var_os("GMFN_DATA_DIR") {
        Some(path) => Ok(std::path::absolute(path)?),
        None => default_home(),
    }
}

fn directory_lock(path: &Path, exclusive: bool) -> Result<Arc<File>> {
    let lock = lock_file(&path.join(LOCK))?;
    if exclusive {
        lock.try_lock()
            .context("Папка занята: закройте Minecraft и дождитесь завершения операций лаунчера")?;
    } else {
        lock.lock_shared()?;
    }
    Ok(Arc::new(lock))
}

impl Library {
    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        let root = std::path::absolute(root)?;
        fs::create_dir_all(&root)?;
        let lock = directory_lock(&root, false)?;
        fs::create_dir_all(root.join("instances"))?;
        Ok(Self {
            home: root.clone(),
            root,
            _location_locks: vec![lock],
        })
    }

    pub fn open_configured() -> Result<Self> {
        Self::at_home(configured_home()?)
    }

    pub fn open_default() -> Result<Self> {
        Self::at_home(default_home()?)
    }

    fn at_home(home: PathBuf) -> Result<Self> {
        fs::create_dir_all(&home)?;
        let lock = directory_lock(&home, false)?;
        let root = Directories::read(&home)?.active;
        let mut locks = vec![lock];
        if let Some(path) = &root {
            ensure!(
                path.join("instances").is_dir(),
                "Выбранная папка данных недоступна: {}",
                path.display()
            );
            locks.push(directory_lock(path, false)?);
        } else {
            fs::create_dir_all(home.join("instances"))?;
        }
        Ok(Self {
            root: root.unwrap_or_else(|| home.clone()),
            home,
            _location_locks: locks,
        })
    }

    pub fn change_data_directory(destination: &Path) -> Result<()> {
        change_directory(&configured_home()?, destination)
    }

    pub fn configured_directory() -> Result<PathBuf> {
        let home = configured_home()?;
        Ok(Directories::read(&home)?.active.unwrap_or(home))
    }
}

fn empty_destination(path: &Path) -> Result<()> {
    for entry in fs::read_dir(path)? {
        ensure!(
            entry?.file_name() == LOCK,
            "Папка не пуста. Выберите пустую папку для копии библиотеки"
        );
    }
    Ok(())
}

fn change_directory(home: &Path, destination: &Path) -> Result<()> {
    ensure!(destination.is_absolute(), "Укажите полный путь к папке");
    fs::create_dir_all(home)?;
    let _home_lock = directory_lock(home, true)?;
    let mut dirs = Directories::read(home)?;
    let source = dirs.active(home).to_owned();
    let home_path = home.canonicalize()?;
    let source_path = source.canonicalize().ok();
    let ancestor = destination
        .ancestors()
        .find(|p| p.exists())
        .context("Диск или папка недоступны")?;
    let missing = destination.strip_prefix(ancestor)?;
    ensure!(
        missing
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_))),
        "Укажите путь без переходов через отсутствующую папку"
    );
    let target = ancestor.canonicalize()?.join(missing);
    if Some(&target) == source_path.as_ref() {
        return Ok(());
    }
    let returning_home = target == home_path;
    let known = returning_home || dirs.copies.contains(&target);
    if !known {
        let src = source_path.as_ref().context(
            "Текущая библиотека недоступна для копирования. Выберите прежнюю папку данных.",
        )?;
        for root in dirs.copies.iter().chain([&home_path, src]) {
            ensure!(
                !target.starts_with(root) && !root.starts_with(&target),
                "Выберите папку вне существующих библиотек"
            );
        }
        fs::create_dir_all(destination)?;
        empty_destination(destination)?;
    }
    let _source_lock = if dirs.active.is_some() && source_path.is_some() {
        Some(directory_lock(&source, true)?)
    } else {
        None
    };
    let _target_lock = if returning_home {
        None
    } else {
        Some(directory_lock(destination, true)?)
    };
    dirs.active = (!returning_home).then(|| destination.to_owned());
    if !known {
        dirs.copies.push(target);
    }
    let save = || {
        replace_file(&home.join(LOCATION), |f| {
            Ok(serde_json::to_writer(f, &dirs)?)
        })
    };
    if known {
        ensure!(
            destination.join("instances").is_dir(),
            "Не найдена сохранённая библиотека"
        );
        Library::read_state(destination)?;
        return save();
    }
    if source == home {
        fs::create_dir_all(source.join("instances"))?;
    }
    empty_destination(destination)?;
    copy_library(&source, destination, save)
}

fn copy_library(
    source: &Path,
    destination: &Path,
    save: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let staging = tempfile::tempdir_in(destination)?;
    let mut copied = Vec::new();
    for name in [
        "library.json",
        "instances",
        "cache",
        "runtimes",
        "skins",
        "game-options.json",
    ] {
        let path = source.join(name);
        match path.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            result => {
                result?;
            }
        }
        copy_entry(&path, &staging.path().join(name), source)?;
        copied.push(name);
    }
    ensure!(
        staging.path().join("instances").is_dir(),
        "Не найдена библиотека для копирования"
    );
    Library::read_state(staging.path())?;
    let mut published = Vec::new();
    let result = (|| {
        for name in copied {
            ensure!(
                !destination.join(name).try_exists()?,
                "В выбранной папке появился {name}"
            );
            fs::rename(staging.path().join(name), destination.join(name))?;
            published.push(name);
        }
        save()
    })();
    if result.is_err() {
        for name in published {
            fs::rename(destination.join(name), staging.path().join(name))?;
        }
    }
    result
}

fn copy_entry(source: &Path, target: &Path, _root: &Path) -> Result<()> {
    let metadata = source.symlink_metadata()?;
    #[cfg(unix)]
    if metadata.is_symlink() {
        let link = fs::read_link(source)?;
        ensure!(
            link.is_relative() && source.canonicalize()?.starts_with(_root.canonicalize()?),
            "Ссылка ведёт за пределы библиотеки: {}",
            source.display()
        );
        return Ok(std::os::unix::fs::symlink(link, target)?);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(
            metadata.file_attributes() & 0x400 == 0,
            "Нельзя скопировать ссылку или точку подключения: {}",
            source.display()
        );
    }
    if metadata.is_dir() {
        fs::create_dir(target)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            copy_entry(&entry.path(), &target.join(entry.file_name()), _root)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_directories_preserves_data_scope_and_recovers_an_offline_drive() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let home = temp.path().join("default");
        let new = temp.path().join("Новая папка");
        let lib = Library::at_home(home.clone())?;
        lib.set_local_nickname(Some("Player"))?;
        lib.update_settings(|s| s.fullscreen = Some(true))?;
        fs::create_dir_all(home.join("instances/My World/game/saves"))?;
        let world = "instances/My World/game/saves/world.dat";
        fs::write(home.join(world), b"world")?;
        assert!(change_directory(&home, &new).is_err());
        drop(lib);
        change_directory(&home, &new)?;
        let copied = Library::at_home(home.clone())?;
        assert_eq!(copied.root(), new);
        assert_eq!(copied.credential_root(), home);
        assert_eq!(copied.state()?.settings.fullscreen, Some(true));
        assert_eq!(fs::read(new.join(world))?, b"world");
        copied.set_local_nickname(Some("Second"))?;
        drop(copied);
        let nonempty = temp.path().join("occupied");
        fs::create_dir(&nonempty)?;
        fs::write(nonempty.join("keep"), b"mine")?;
        assert!(change_directory(&home, &nonempty).is_err());
        assert_eq!(fs::read_dir(nonempty)?.count(), 1);
        let nested = new.join("instances/not-created");
        assert!(change_directory(&home, &nested).is_err());
        assert!(!nested.exists());
        let offline = temp.path().join("offline");
        fs::rename(&new, &offline)?;
        assert!(Library::at_home(home.clone()).is_err());
        change_directory(&home, &home)?;
        assert_eq!(
            Library::at_home(home.clone())?
                .state()?
                .local_nickname
                .as_deref(),
            Some("Player")
        );
        fs::rename(offline, &new)?;
        change_directory(&home, &new)?;
        assert_eq!(
            Library::at_home(home)?.state()?.local_nickname.as_deref(),
            Some("Second")
        );
        Ok(())
    }

    #[test]
    fn a_failed_location_commit_leaves_an_empty_destination_for_retry() -> Result<()> {
        let source = tempfile::tempdir()?;
        let target = tempfile::tempdir()?;
        fs::create_dir(source.path().join("instances"))?;
        fs::write(source.path().join("instances/world"), b"world")?;
        assert!(copy_library(source.path(), target.path(), || anyhow::bail!("read only")).is_err());
        assert_eq!(fs::read_dir(target.path())?.count(), 0);
        copy_library(source.path(), target.path(), || Ok(()))?;
        assert_eq!(fs::read(target.path().join("instances/world"))?, b"world");
        Ok(())
    }
}
