mod location;
mod names;
pub use names::NameConflict;

use crate::accounts::Account;
use crate::catalog::{CatalogEntry, VersionFilters};
use crate::loaders::Loader;
use crate::storage::{lock_file, lock_instance, replace_file};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{BufReader, ErrorKind, Read, Write};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use uuid::Uuid;

const MAX_BANNER_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InstanceSort {
    #[default]
    Name,
    LastLaunched,
    Playtime,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RenamePolicy {
    #[default]
    Ask,
    Always,
    Never,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BannerKind {
    #[default]
    Hero,
    Thumbnail,
}

impl BannerKind {
    pub(crate) fn file_name(self) -> &'static str {
        match self {
            Self::Hero => "banner",
            Self::Thumbnail => "thumbnail",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub filters: VersionFilters,
    pub default_memory_mib: NonZeroU32,
    pub sync_game_options: bool,
    pub fullscreen: Option<bool>,
    pub discord_rpc: bool,
    pub check_mod_updates: bool,
    pub minimize_when_idle: bool,
    pub instance_sort: InstanceSort,
    pub rename_policy: RenamePolicy,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            filters: VersionFilters::default(),
            default_memory_mib: NonZeroU32::new(2048).unwrap(),
            sync_game_options: true,
            fullscreen: None,
            discord_rpc: true,
            check_mod_updates: false,
            minimize_when_idle: false,
            instance_sort: InstanceSort::default(),
            rename_policy: RenamePolicy::default(),
        }
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Instance {
    pub id: Uuid,
    pub version_id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    directory_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip_mod_update_check: Option<bool>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) mod_update_exclusions: BTreeMap<String, bool>,
    pub memory_mib: Option<NonZeroU32>,
    #[serde(default)]
    pub loader: Option<Loader>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_pack: Option<PackOrigin>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub pinned: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackOrigin {
    pub source: crate::content::Source,
    pub project: String,
    pub version: String,
}

impl Instance {
    pub fn checks_mod_updates(&self, settings: &Settings) -> bool {
        self.skip_mod_update_check
            .map_or(settings.check_mod_updates, |skip| !skip)
    }

    pub fn effective_memory_mib(&self, settings: &Settings) -> NonZeroU32 {
        self.memory_mib.unwrap_or(settings.default_memory_mib)
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayActivity {
    pub version_id: String,
    pub launches: u64,
    pub last_launch: u64,
    pub duration_ms: u64,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryState {
    format_version: u32,
    pub settings: Settings,
    pub instances: Vec<Instance>,
    pub selected_instance: Option<Uuid>,
    pub local_nickname: Option<String>,
    #[serde(default)]
    pub accounts: Vec<Account>,
    #[serde(default)]
    pub selected_account: Option<Uuid>,
    #[serde(default)]
    pub skins: Vec<crate::wardrobe::SavedSkin>,
    #[serde(default)]
    pub play_activity: BTreeMap<Uuid, PlayActivity>,
}

impl Default for LibraryState {
    fn default() -> Self {
        Self {
            format_version: 2,
            settings: Settings::default(),
            instances: Vec::new(),
            selected_instance: None,
            local_nickname: None,
            accounts: Vec::new(),
            selected_account: None,
            skins: Vec::new(),
            play_activity: BTreeMap::new(),
        }
    }
}

impl LibraryState {
    pub fn instance(&self, id: Uuid) -> Result<&Instance> {
        self.instances
            .iter()
            .find(|i| i.id == id)
            .context("Сборка не найдена")
    }

    fn instance_mut(&mut self, id: Uuid) -> Result<&mut Instance> {
        self.instances
            .iter_mut()
            .find(|i| i.id == id)
            .context("Сборка не найдена")
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Banner {
    pub path: PathBuf,
    pub media_type: &'static str,
}

#[derive(Debug, Clone)]
pub struct Library {
    root: PathBuf,
    home: PathBuf,
    _location_locks: Vec<Arc<File>>,
}

impl Library {
    pub fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn credential_root(&self) -> &Path {
        &self.home
    }

    pub fn state(&self) -> Result<LibraryState> {
        Self::read_state(&self.root)
    }

    fn read_state(root: &Path) -> Result<LibraryState> {
        let file = match File::open(root.join("library.json")) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(LibraryState::default()),
            Err(e) => return Err(e.into()),
        };
        let mut state: LibraryState = serde_json::from_reader(BufReader::new(file))
            .context("Не удалось прочитать library.json; исходный файл сохранён")?;
        ensure!(
            matches!(state.format_version, 1 | 2),
            "Неизвестная версия формата library.json: {}",
            state.format_version
        );
        let mut ids = std::collections::HashSet::new();
        let mut directories = std::collections::HashSet::new();
        for instance in &state.instances {
            ensure!(
                ids.insert(instance.id),
                "В library.json повторяется ID сборки: {}",
                instance.id
            );
            ensure!(
                directories.insert(instance.directory()?.to_ascii_lowercase()),
                "Две записи library.json указывают на одну папку сборки"
            );
        }
        if state.accounts.is_empty()
            && let Some(name) = &state.local_nickname
        {
            let account = Account::local(name);
            state.selected_account = Some(account.id);
            state.accounts.push(account);
        }
        Ok(state)
    }

    fn lock_state(&self) -> Result<File> {
        // Lock a separate file: library.json is replaced on every successful commit.
        let lock = lock_file(&self.root.join("library.lock"))?;
        lock.lock()?;
        Ok(lock)
    }

    pub(crate) fn update<T>(&self, edit: impl FnOnce(&mut LibraryState) -> Result<T>) -> Result<T> {
        let _lock = self.lock_state()?;
        let mut state = self.state()?;
        let result = edit(&mut state)?;
        self.save_state(&mut state)?;
        Ok(result)
    }

    fn save_state(&self, state: &mut LibraryState) -> Result<()> {
        // Older launchers would discard directoryName and open an empty UUID folder.
        state.format_version = 2;
        replace_file(&self.root.join("library.json"), |file| {
            serde_json::to_writer_pretty(file, state)?;
            Ok(())
        })
    }

    pub fn update_settings(&self, edit: impl FnOnce(&mut Settings)) -> Result<Settings> {
        self.update(|state| {
            edit(&mut state.settings);
            Ok(state.settings.clone())
        })
    }

    pub fn set_local_nickname(&self, name: Option<&str>) -> Result<()> {
        let name = name.map(str::trim);
        if let Some(name) = name {
            ensure!(
                (1..=16).contains(&name.len())
                    && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'),
                "Ник: от 1 до 16 латинских букв, цифр или подчёркиваний"
            );
        }
        self.update(|state| match name {
            Some(name) => state.save_account(Account::local(name)),
            None => state.select_account(None),
        })
    }

    pub fn add_instance(&self, version: &CatalogEntry, name: Option<&str>) -> Result<Instance> {
        self.add_with_loader(version, name, None)
    }

    pub fn add_with_loader(
        &self,
        version: &CatalogEntry,
        name: Option<&str>,
        loader: Option<Loader>,
    ) -> Result<Instance> {
        self.add_prepared(
            version,
            name.unwrap_or(&version.id),
            loader,
            false,
            |_, _| Ok(()),
        )
    }

    pub(crate) fn add_prepared(
        &self,
        version: &CatalogEntry,
        name: &str,
        loader: Option<Loader>,
        number_conflicts: bool,
        prepare: impl FnOnce(&mut Instance, &Path) -> Result<()>,
    ) -> Result<Instance> {
        let mut instance = Instance {
            id: Uuid::new_v4(),
            name: checked_name(name)?,
            version_id: version.id.clone(),
            loader,
            memory_mib: None,
            skip_mod_update_check: None,
            mod_update_exclusions: BTreeMap::new(),
            directory_name: None,
            catalog_pack: None,
            pinned: false,
        };
        let instances = self.root.join("instances");
        let staging = tempfile::Builder::new()
            .prefix(".creating-")
            .tempdir_in(&instances)?;
        fs::create_dir(staging.path().join("game"))?;
        prepare(&mut instance, staging.path())?;
        let mut published = None;
        let result = self.update(|state| {
            instance.skip_mod_update_check = Some(!state.settings.check_mod_updates);
            let directory = match self.available_directory(state, &instance.name, None) {
                Err(error) if number_conflicts && error.is::<NameConflict>() => {
                    instance.name = error.downcast::<NameConflict>()?.suggestion;
                    self.available_directory(state, &instance.name, None)?
                }
                other => other?,
            };
            let folder = instances.join(&directory);
            fs::rename(staging.path(), &folder)?;
            published = Some(folder);
            instance.directory_name = Some(directory);
            state.selected_instance = Some(instance.id);
            state.instances.push(instance.clone());
            Ok(instance)
        });
        if result.is_err()
            && let Some(folder) = published
        {
            fs::rename(&folder, staging.path()).context("Не удалось откатить создание сборки")?;
        }
        result
    }

    /// Remove the card and its files. A warning means the card was removed but some files remain.
    pub fn remove_instance(&self, id: Uuid) -> Result<Option<String>> {
        let (folder, lock) = self.update(|state| {
            let folder = self
                .root
                .join("instances")
                .join(state.instance(id)?.directory()?);
            let lock = match folder.symlink_metadata() {
                Ok(metadata) => {
                    ensure!(
                        metadata.is_dir(),
                        "Путь сборки не является обычной папкой: {}",
                        folder.display()
                    );
                    crate::mods::checked_directory(self, &folder)?;
                    let lock = lock_instance(&folder)?;
                    crate::content::recover_pending(&folder)?;
                    Some(lock)
                }
                Err(error) if error.kind() == ErrorKind::NotFound => None,
                Err(error) => return Err(error).context("Не удалось проверить папку сборки"),
            };
            state.instances.retain(|instance| instance.id != id);
            if state.selected_instance == Some(id) {
                state.selected_instance = state.instances.first().map(|instance| instance.id);
            }
            Ok((folder, lock))
        })?;
        let Some(lock) = lock else { return Ok(None) };
        // Windows needs the lock handle closed before its directory can be removed.
        drop(lock);
        match fs::remove_dir_all(&folder) {
            Ok(()) => Ok(None),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Ok(Some(format!(
                "Сборка удалена из библиотеки. Не удалось очистить папку {}: {error}",
                folder.display()
            ))),
        }
    }

    pub fn select(&self, id: Uuid) -> Result<()> {
        self.update(|state| {
            state.instance(id)?;
            state.selected_instance = Some(id);
            Ok(())
        })
    }

    pub fn rename(&self, id: Uuid, name: &str) -> Result<()> {
        self.rename_with_folder(id, name, false)
    }

    pub fn rename_with_folder(&self, id: Uuid, name: &str, rename_folder: bool) -> Result<()> {
        let name = checked_name(name)?;
        // Keep the library lock through the directory move, metadata commit and rollback.
        // On Windows the launch-lock handle has to be closed immediately before a move.
        let _library = self.lock_state()?;
        let mut state = self.state()?;
        let mut moved = None;
        let result = (|| {
            let new_directory = self.available_directory(&state, &name, Some(id))?;
            let current_dir = state.instance(id)?.directory()?;
            if state.instance(id)?.name == name && (!rename_folder || current_dir == new_directory)
            {
                return Ok(());
            }
            if rename_folder {
                if current_dir != new_directory {
                    let instances = self.root.join("instances");
                    let old_folder = instances.join(&current_dir);
                    let new_folder = instances.join(&new_directory);
                    match old_folder.symlink_metadata() {
                        Ok(metadata) => {
                            ensure!(
                                metadata.is_dir(),
                                "Путь сборки не является обычной папкой: {}",
                                old_folder.display()
                            );
                            crate::mods::checked_directory(self, &old_folder)?;
                            let lock = lock_instance(&old_folder)?;
                            crate::content::recover_pending(&old_folder)?;
                            drop(lock);
                            fs::rename(&old_folder, &new_folder)
                                .context("Не удалось переименовать папку сборки")?;
                            moved = Some((old_folder, new_folder));
                        }
                        Err(error) if error.kind() == ErrorKind::NotFound => {}
                        Err(error) => {
                            return Err(error).context("Не удалось проверить папку сборки");
                        }
                    }
                }
                state.instance_mut(id)?.directory_name = Some(new_directory);
            }
            state.instance_mut(id)?.name = name;
            self.save_state(&mut state)
        })();
        match (result, moved) {
            (Err(error), Some((old_folder, new_folder))) => {
                fs::rename(&new_folder, &old_folder)
                    .with_context(|| format!("Не удалось откатить переименование после ошибки: {error:#}"))?;
                Err(error)
            }
            (result, _) => result,
        }
    }

    pub fn set_memory(&self, id: Uuid, memory_mib: Option<NonZeroU32>) -> Result<()> {
        self.update(|state| {
            state.instance_mut(id)?.memory_mib = memory_mib;
            Ok(())
        })
    }

    pub(crate) fn set_mod_update_exclusion(
        &self,
        id: Uuid,
        key: String,
        excluded: bool,
    ) -> Result<()> {
        self.update(|state| {
            state
                .instance_mut(id)?
                .mod_update_exclusions
                .insert(key, excluded);
            Ok(())
        })
    }

    pub fn set_mod_update_check(&self, id: Uuid, enabled: bool) -> Result<()> {
        self.update(|state| {
            state.instance_mut(id)?.skip_mod_update_check = Some(!enabled);
            Ok(())
        })
    }

    pub fn set_pinned(&self, id: Uuid, pinned: bool) -> Result<()> {
        self.update(|state| {
            state.instance_mut(id)?.pinned = pinned;
            Ok(())
        })
    }

    fn folder(&self, id: Uuid) -> Result<PathBuf> {
        Ok(self
            .root
            .join("instances")
            .join(self.state()?.instance(id)?.directory()?))
    }

    pub(crate) fn lock_instance(&self, id: Uuid) -> Result<(PathBuf, File)> {
        // Do not recreate the directory or take a new launch lock after removal commits.
        let _library = self.lock_state()?;
        let folder = self.folder(id)?;
        // Recovery and mutation may only touch a real directory owned by this library.
        crate::mods::checked_directory(self, &self.root.join("instances"))?;
        fs::create_dir_all(&folder)?;
        crate::mods::checked_directory(self, &folder)?;
        let lock = lock_instance(&folder)?;
        crate::content::recover_pending(&folder)?;
        Ok((folder, lock))
    }

    pub fn game_dir(&self, id: Uuid) -> Result<PathBuf> {
        Ok(self.folder(id)?.join("game"))
    }

    pub fn banner(&self, id: Uuid) -> Result<Option<Banner>> {
        self.banner_of(id, BannerKind::Hero)
    }

    pub fn banner_of(&self, id: Uuid, kind: BannerKind) -> Result<Option<Banner>> {
        let path = self.folder(id)?.join(kind.file_name());
        let file = match File::open(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let mut header = Vec::with_capacity(12);
        file.take(12).read_to_end(&mut header)?;
        Ok(Some(Banner {
            path,
            media_type: image_type(&header)?,
        }))
    }

    /// Copy the chosen image into the instance so moving the original cannot break it.
    /// `None` restores the default banner supplied by the UI.
    pub fn set_banner(&self, id: Uuid, source: Option<&Path>) -> Result<()> {
        self.set_banner_of(id, BannerKind::Hero, source)
    }

    pub fn set_banner_of(&self, id: Uuid, kind: BannerKind, source: Option<&Path>) -> Result<()> {
        let Some(source) = source else {
            let _lock = self.lock_state()?;
            return match fs::remove_file(self.folder(id)?.join(kind.file_name())) {
                Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
                result => Ok(result?),
            };
        };
        let mut data = Vec::new();
        File::open(source)?
            .take(MAX_BANNER_BYTES + 1)
            .read_to_end(&mut data)?;
        self.set_banner_bytes_of(id, kind, &data)
    }

    pub fn set_banner_bytes(&self, id: Uuid, data: &[u8]) -> Result<()> {
        self.set_banner_bytes_of(id, BannerKind::Hero, data)
    }

    pub fn set_banner_bytes_of(&self, id: Uuid, kind: BannerKind, data: &[u8]) -> Result<()> {
        let _lock = self.lock_state()?;
        write_banner(&self.folder(id)?.join(kind.file_name()), data)
    }
}

fn write_banner(path: &Path, data: &[u8]) -> Result<()> {
    ensure!(
        data.len() as u64 <= MAX_BANNER_BYTES,
        "Шапка должна быть не больше 16 МиБ"
    );
    image_type(data)?;
    replace_file(path, |file| Ok(file.write_all(data)?))
}

fn image_type(bytes: &[u8]) -> Result<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Ok("image/png");
    }
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        return Ok("image/jpeg");
    }
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        return Ok("image/webp");
    }
    anyhow::bail!("Выбери шапку в формате PNG, JPEG или WebP")
}

pub(crate) fn checked_name(name: &str) -> Result<String> {
    let name = name.trim();
    ensure!(
        !name.is_empty() && name.chars().count() <= 128 && !name.chars().any(char::is_control),
        "Название сборки должно содержать от 1 до 128 печатных символов"
    );
    Ok(name.to_owned())
}
