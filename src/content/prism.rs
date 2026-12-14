use super::packs::pack_path;
use crate::catalog::Mojang;
use crate::library::{Instance, Library, checked_name};
use crate::loaders::{Loader, LoaderKind};
use crate::remote::{bytes, identifier};
use crate::storage::ensure_unlinked;
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{BufWriter, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use zip::ZipArchive;

const PACK: &str = "mmc-pack.json";
const CONFIG: &str = "instance.cfg";
const PATCHES_DIR: &str = "patches";
const GAME_DIRECTORIES: [&str; 2] = ["minecraft", ".minecraft"];
const MAX_METADATA: u64 = 1 << 20;
const MAX_ZIP_ENTRIES: usize = 100_000;
const MAX_ZIP_GAME_BYTES: u64 = 64 << 30;
const COPY_BUF_BYTES: usize = 256 * 1024;
const LARGE_FILE_BYTES: u64 = 4 << 20;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(60);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportProgress {
    pub stage: String,
    pub completed_files: u64,
    pub total_files: u64,
    pub completed_bytes: u64,
    pub total_bytes: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pack {
    format_version: u32,
    components: Vec<Component>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Component {
    uid: String,
    version: Option<String>,
    cached_version: Option<String>,
    #[serde(default)]
    disabled: bool,
    #[serde(default)]
    dependency_only: bool,
}

#[derive(Deserialize)]
struct PatchFile {
    version: Option<String>,
}

#[derive(Default)]
struct Patches {
    uids: HashSet<String>,
    versions: HashMap<String, String>,
}

impl Patches {
    fn has(&self, uid: &str) -> bool {
        self.uids.contains(uid)
    }

    fn version(&self, uid: &str) -> Option<&str> {
        self.versions.get(uid).map(String::as_str)
    }

    fn insert(&mut self, uid: String, data: Option<&[u8]>) {
        if let Some(raw) = data
            && let Ok(parsed) = serde_json::from_slice::<PatchFile>(
                raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(raw),
            )
            && let Some(version) = parsed.version
            && !version.is_empty()
        {
            self.versions.insert(uid.clone(), version);
        }
        self.uids.insert(uid);
    }
}

struct Reporter<'a> {
    emit: &'a mut dyn FnMut(ImportProgress),
    cancel: Option<&'a AtomicBool>,
    last: Option<Instant>,
}

impl<'a> Reporter<'a> {
    fn new(emit: &'a mut dyn FnMut(ImportProgress), cancel: Option<&'a AtomicBool>) -> Self {
        Self {
            emit,
            cancel,
            last: None,
        }
    }

    fn check_cancelled(&self) -> Result<()> {
        if self.cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            bail!("Импорт из Prism Launcher отменён");
        }
        Ok(())
    }

    fn send(
        &mut self,
        stage: &str,
        completed_files: u64,
        total_files: u64,
        completed_bytes: u64,
        total_bytes: u64,
        force: bool,
    ) {
        let now = Instant::now();
        if !force
            && self
                .last
                .is_some_and(|prev| now.duration_since(prev) < PROGRESS_INTERVAL)
        {
            return;
        }
        self.last = Some(now);
        (self.emit)(ImportProgress {
            stage: stage.to_owned(),
            completed_files,
            total_files,
            completed_bytes,
            total_bytes,
        });
    }
}

pub fn instances_dir() -> Option<PathBuf> {
    let path = dirs::data_dir()?.join("PrismLauncher").join("instances");
    path.is_dir().then_some(path)
}

pub fn import(lib: &Library, source: &Path) -> Result<Instance> {
    import_with_progress(lib, source, |_| {}, None)
}

pub fn import_with_progress(
    lib: &Library,
    source: &Path,
    mut progress: impl FnMut(ImportProgress),
    cancel: Option<&AtomicBool>,
) -> Result<Instance> {
    let mut reporter = Reporter::new(&mut progress, cancel);
    reporter.check_cancelled()?;
    reporter.send("prepare", 0, 0, 0, 0, true);
    let metadata = source
        .metadata()
        .with_context(|| format!("Не удалось открыть {}", source.display()))?;
    if metadata.is_dir() {
        import_folder(lib, source, &mut reporter)
    } else {
        ensure!(
            metadata.is_file(),
            "Выберите папку сборки Prism или ZIP-архив"
        );
        import_zip(lib, source, &mut reporter)
    }
}

fn read_file(root: &Path, name: &str) -> Result<Vec<u8>> {
    let path = root.join(name);
    (|| {
        let metadata = path.symlink_metadata()?;
        ensure_unlinked(&path, &metadata)?;
        ensure!(metadata.is_file(), "Ожидался обычный файл");
        bytes(File::open(&path)?, MAX_METADATA)
    })()
    .with_context(|| format!("В папке сборки Prism не удалось прочитать {name}"))
}

fn read_optional_file(root: &Path, name: &str) -> Result<Vec<u8>> {
    let path = root.join(name);
    match path.symlink_metadata() {
        Ok(_) => read_file(root, name),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => {
            Err(error).with_context(|| format!("В папке сборки Prism не удалось прочитать {name}"))
        }
    }
}

fn read_folder_patches(root: &Path) -> Result<Patches> {
    let dir = root.join(PATCHES_DIR);
    let metadata = match dir.symlink_metadata() {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Patches::default()),
        Err(error) => return Err(error.into()),
    };
    if !metadata.is_dir() || ensure_unlinked(&dir, &metadata).is_err() {
        return Ok(Patches::default());
    }
    let mut patches = Patches::default();
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let path = entry.path();
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let Some(uid) = strip_json_suffix(&name) else {
            continue;
        };
        let Ok(meta) = path.symlink_metadata() else {
            continue;
        };
        if !meta.is_file() || ensure_unlinked(&path, &meta).is_err() {
            continue;
        }
        let data = File::open(&path)
            .ok()
            .and_then(|file| bytes(file, MAX_METADATA).ok());
        patches.insert(uid.to_owned(), data.as_deref());
    }
    Ok(patches)
}

fn strip_json_suffix(name: &str) -> Option<&str> {
    let (stem, ext) = name.rsplit_once('.')?;
    (!stem.is_empty() && ext.eq_ignore_ascii_case("json")).then_some(stem)
}

fn normalize_zip_name(raw: &str) -> Cow<'_, str> {
    let replaced = if raw.contains('\\') {
        Cow::Owned(raw.replace('\\', "/"))
    } else {
        Cow::Borrowed(raw)
    };
    match replaced {
        Cow::Borrowed(s) => Cow::Borrowed(s.trim_start_matches("./")),
        Cow::Owned(s) => {
            let trimmed = s.trim_start_matches("./");
            if trimmed.len() == s.len() {
                Cow::Owned(s)
            } else {
                Cow::Owned(trimmed.to_owned())
            }
        }
    }
}

fn is_macos_junk(name: &str) -> bool {
    name.starts_with("__MACOSX/") || name == "__MACOSX"
}

fn import_folder(lib: &Library, source: &Path, reporter: &mut Reporter<'_>) -> Result<Instance> {
    let pack = read_file(source, PACK)?;
    let config = read_optional_file(source, CONFIG)?;
    let patches = read_folder_patches(source)?;
    let mut game = None;
    for name in GAME_DIRECTORIES {
        let path = source.join(name);
        match path.symlink_metadata() {
            Ok(metadata) => {
                ensure_unlinked(&path, &metadata)?;
                ensure!(metadata.is_dir(), "Ожидалась папка {}", path.display());
                let path = path.canonicalize()?;
                ensure!(
                    !lib.root()
                        .join("instances")
                        .canonicalize()?
                        .starts_with(&path),
                    "Библиотека GMFN находится внутри импортируемой игровой папки"
                );
                game = Some(path);
                break;
            }
            Err(error) if error.kind() == ErrorKind::NotFound => (),
            Err(error) => return Err(error.into()),
        }
    }
    add_instance(
        lib,
        &pack,
        &config,
        &patches,
        source.file_name(),
        reporter,
        |target, reporter| {
            if let Some(game) = game {
                let target = target.canonicalize()?;
                let mut total_files = 0u64;
                let mut total_bytes = 0u64;
                let mut top_entries = Vec::new();
                for entry in fs::read_dir(&game)? {
                    reporter.check_cancelled()?;
                    let entry = entry?;
                    let name = entry.file_name();
                    if keep_game_entry(&name) {
                        let path = entry.path();
                        scan_entry(&path, &mut total_files, &mut total_bytes, reporter)?;
                        top_entries.push((path, target.join(name)));
                    }
                }
                reporter.send("copy", 0, total_files, 0, total_bytes, true);
                let mut done_files = 0u64;
                let mut done_bytes = 0u64;
                let mut buf = vec![0u8; COPY_BUF_BYTES];
                let result = (|| -> Result<()> {
                    for (src, dst) in top_entries {
                        copy_game_entry(
                            &src,
                            &dst,
                            &mut done_files,
                            total_files,
                            &mut done_bytes,
                            total_bytes,
                            &mut buf,
                            reporter,
                        )?;
                    }
                    Ok(())
                })();
                if result.is_err() {
                    clear_readonly_tree(&target);
                }
                result?;
                reporter.send(
                    "finish",
                    total_files,
                    total_files,
                    total_bytes,
                    total_bytes,
                    true,
                );
            }
            Ok(())
        },
    )
}

fn scan_entry(
    source: &Path,
    total_files: &mut u64,
    total_bytes: &mut u64,
    reporter: &mut Reporter<'_>,
) -> Result<()> {
    reporter.check_cancelled()?;
    let metadata = source.symlink_metadata()?;
    ensure_unlinked(source, &metadata)?;
    if metadata.is_dir() {
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            scan_entry(&entry.path(), total_files, total_bytes, reporter)?;
        }
    } else {
        ensure!(
            metadata.is_file(),
            "Нельзя скопировать {}",
            source.display()
        );
        *total_files += 1;
        *total_bytes = total_bytes.saturating_add(metadata.len());
        reporter.send("scan", 0, *total_files, 0, *total_bytes, false);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn copy_game_entry(
    source: &Path,
    target: &Path,
    done_files: &mut u64,
    total_files: u64,
    done_bytes: &mut u64,
    total_bytes: u64,
    buf: &mut [u8],
    reporter: &mut Reporter<'_>,
) -> Result<()> {
    reporter.check_cancelled()?;
    let metadata = source.symlink_metadata()?;
    ensure_unlinked(source, &metadata)?;
    if metadata.is_dir() {
        fs::create_dir(target)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            copy_game_entry(
                &entry.path(),
                &target.join(entry.file_name()),
                done_files,
                total_files,
                done_bytes,
                total_bytes,
                buf,
                reporter,
            )?;
        }
    } else {
        ensure!(
            metadata.is_file(),
            "Нельзя скопировать {}",
            source.display()
        );
        let size = metadata.len();
        if size <= LARGE_FILE_BYTES {
            fs::copy(source, target)
                .with_context(|| format!("Не удалось скопировать {}", source.display()))?;
            *done_bytes = done_bytes.saturating_add(size);
        } else {
            let mut input = File::open(source)
                .with_context(|| format!("Не удалось открыть {}", source.display()))?;
            let mut output = BufWriter::with_capacity(
                COPY_BUF_BYTES,
                File::create(target)
                    .with_context(|| format!("Не удалось создать {}", target.display()))?,
            );
            loop {
                reporter.check_cancelled()?;
                let read = input.read(buf)?;
                if read == 0 {
                    break;
                }
                output.write_all(&buf[..read])?;
                *done_bytes = done_bytes.saturating_add(read as u64);
                reporter.send(
                    "copy",
                    *done_files,
                    total_files,
                    *done_bytes,
                    total_bytes,
                    false,
                );
            }
            output.flush()?;
        }
        *done_files += 1;
        reporter.send(
            "copy",
            *done_files,
            total_files,
            *done_bytes,
            total_bytes,
            false,
        );
    }
    Ok(())
}

fn clear_readonly_tree(root: &Path) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if let Ok(meta) = path.symlink_metadata() {
            if meta.permissions().readonly() {
                let mut perms = meta.permissions();
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let add = if meta.is_dir() { 0o700 } else { 0o200 };
                    perms.set_mode(perms.mode() | add);
                }
                #[cfg(not(unix))]
                #[allow(clippy::permissions_set_readonly_false)]
                perms.set_readonly(false);
                let _ = fs::set_permissions(&path, perms);
            }
            if meta.is_dir() {
                clear_readonly_tree(&path);
            }
        }
    }
}

fn import_zip(lib: &Library, source: &Path, reporter: &mut Reporter<'_>) -> Result<Instance> {
    let mut zip =
        ZipArchive::new(File::open(source)?).context("Не удалось открыть ZIP сборки Prism")?;
    ensure!(
        zip.len() <= MAX_ZIP_ENTRIES,
        "Слишком много файлов в ZIP сборки Prism"
    );
    let mut pack_index = None;
    let mut root_candidates = Vec::new();
    for index in 0..zip.len() {
        let Some(raw) = zip.name_for_index(index) else {
            continue;
        };
        let normalized = normalize_zip_name(raw);
        if is_macos_junk(&normalized) {
            continue;
        }
        if normalized == PACK {
            pack_index = Some(index);
            break;
        }
        if let Some(root) = normalized.strip_suffix("/mmc-pack.json")
            && !root.contains('/')
        {
            root_candidates.push((root.to_owned(), index));
        }
    }
    let (prefix, pack_index) = if let Some(index) = pack_index {
        (String::new(), index)
    } else {
        let mut iter = root_candidates.into_iter();
        let (root, index) = iter
            .next()
            .context("В ZIP сборки Prism нет mmc-pack.json")?;
        ensure!(
            iter.next().is_none(),
            "В ZIP найдено несколько сборок Prism"
        );
        pack_path(&root)?;
        (format!("{root}/"), index)
    };
    let pack = read_archive_index(&mut zip, pack_index, PACK)?;
    let config_path = format!("{prefix}{CONFIG}");
    let config_index = find_zip_entry(&zip, &config_path);
    let config = match config_index {
        Some(index) => read_archive_index(&mut zip, index, CONFIG)?,
        None => Vec::new(),
    };
    let patches = read_zip_patches(&mut zip, &prefix)?;
    add_instance(
        lib,
        &pack,
        &config,
        &patches,
        source.file_stem(),
        reporter,
        |target, reporter| {
            let game = GAME_DIRECTORIES
                .iter()
                .map(|name| format!("{prefix}{name}/"))
                .find(|folder| {
                    (0..zip.len()).any(|index| {
                        zip.name_for_index(index).is_some_and(|raw| {
                            let normalized = normalize_zip_name(raw);
                            !is_macos_junk(&normalized) && normalized.starts_with(folder)
                        })
                    })
                });
            if let Some(game) = game {
                let result = extract_game(&mut zip, &game, target, reporter);
                if result.is_err() {
                    clear_readonly_tree(target);
                }
                result?;
            }
            Ok(())
        },
    )
}

fn find_zip_entry(zip: &ZipArchive<File>, expected: &str) -> Option<usize> {
    for index in 0..zip.len() {
        let Some(raw) = zip.name_for_index(index) else {
            continue;
        };
        let normalized = normalize_zip_name(raw);
        if !is_macos_junk(&normalized) && normalized == expected {
            return Some(index);
        }
    }
    None
}

fn read_archive_index(zip: &mut ZipArchive<File>, index: usize, label: &str) -> Result<Vec<u8>> {
    (|| {
        let file = zip.by_index(index)?;
        ensure!(!file.is_symlink(), "Ссылка в ZIP сборки Prism");
        ensure!(file.is_file(), "Ожидался обычный файл");
        bytes(file, MAX_METADATA)
    })()
    .with_context(|| format!("В ZIP сборки Prism не удалось прочитать {label}"))
}

fn read_zip_patches(zip: &mut ZipArchive<File>, prefix: &str) -> Result<Patches> {
    let patches_prefix = format!("{prefix}{PATCHES_DIR}/");
    let mut patch_indices = Vec::new();
    for index in 0..zip.len() {
        let Some(raw) = zip.name_for_index(index) else {
            continue;
        };
        let normalized = normalize_zip_name(raw);
        if is_macos_junk(&normalized) {
            continue;
        }
        if let Some(file_name) = normalized.strip_prefix(&patches_prefix)
            && !file_name.contains('/')
            && let Some(uid) = strip_json_suffix(file_name)
        {
            patch_indices.push((uid.to_owned(), index));
        }
    }
    let mut patches = Patches::default();
    for (uid, index) in patch_indices {
        let data = zip
            .by_index(index)
            .ok()
            .filter(|entry| entry.is_file() && !entry.is_symlink())
            .and_then(|entry| bytes(entry, MAX_METADATA).ok());
        patches.insert(uid, data.as_deref());
    }
    Ok(patches)
}

fn extract_game(
    zip: &mut ZipArchive<File>,
    prefix: &str,
    target: &Path,
    reporter: &mut Reporter<'_>,
) -> Result<()> {
    let mut entries = Vec::new();
    let mut total_files = 0u64;
    let mut total_bytes = 0u64;
    for index in 0..zip.len() {
        reporter.check_cancelled()?;
        let Some(raw) = zip.name_for_index(index) else {
            continue;
        };
        let normalized = normalize_zip_name(raw);
        if is_macos_junk(&normalized) {
            continue;
        }
        let Some(name) = normalized.strip_prefix(prefix) else {
            continue;
        };
        if name.is_empty() {
            continue;
        }
        let is_dir = name.ends_with('/');
        let clean = name.strip_suffix('/').unwrap_or(name);
        if clean.is_empty() {
            continue;
        }
        let rel = pack_path(clean)?.to_path_buf();
        let top = rel
            .iter()
            .next()
            .context("Пустой путь в ZIP сборки Prism")?;
        if !keep_game_entry(top) {
            continue;
        }
        let entry = zip.by_index(index)?;
        ensure!(
            !entry.is_symlink(),
            "Ссылка в ZIP сборки Prism: {}",
            entry.name()
        );
        let dir = is_dir || entry.is_dir();
        let size = if dir { 0 } else { entry.size() };
        if !dir {
            total_files += 1;
            total_bytes = total_bytes.saturating_add(size);
            ensure!(
                total_bytes <= MAX_ZIP_GAME_BYTES,
                "Распакованные файлы сборки Prism превышают 64 ГиБ"
            );
        }
        entries.push((index, rel, dir, size));
    }

    reporter.send("extract", 0, total_files, 0, total_bytes, true);
    let mut done_files = 0u64;
    let mut done_bytes = 0u64;
    let mut remaining = MAX_ZIP_GAME_BYTES;
    let mut buf = vec![0u8; COPY_BUF_BYTES];

    for (index, rel, dir, size) in entries {
        reporter.check_cancelled()?;
        let path = target.join(&rel);
        if dir {
            fs::create_dir_all(&path)?;
            continue;
        }
        ensure!(
            size <= remaining,
            "Распакованные файлы сборки Prism превышают 64 ГиБ"
        );
        remaining -= size;
        fs::create_dir_all(
            path.parent()
                .context("Некорректный путь в ZIP сборки Prism")?,
        )?;
        let entry = zip.by_index(index)?;
        let mut reader = entry.take(size + 1);
        let mut output = BufWriter::with_capacity(
            COPY_BUF_BYTES,
            File::create(&path)
                .with_context(|| format!("Не удалось создать {}", path.display()))?,
        );
        let mut copied = 0u64;
        loop {
            reporter.check_cancelled()?;
            let read = reader.read(&mut buf)?;
            if read == 0 {
                break;
            }
            output.write_all(&buf[..read])?;
            copied += read as u64;
            done_bytes = done_bytes.saturating_add(read as u64);
            reporter.send(
                "extract",
                done_files,
                total_files,
                done_bytes,
                total_bytes,
                false,
            );
        }
        output.flush()?;
        ensure!(
            copied == size,
            "Размер файла в ZIP сборки Prism не совпадает: {}",
            path.display()
        );
        done_files += 1;
        reporter.send(
            "extract",
            done_files,
            total_files,
            done_bytes,
            total_bytes,
            false,
        );
    }
    reporter.send(
        "finish",
        total_files,
        total_files,
        total_bytes,
        total_bytes,
        true,
    );
    Ok(())
}

fn keep_game_entry(name: &OsStr) -> bool {
    // Prism's generated caches are rebuilt; its session keys don't belong to the imported profile.
    ![
        ".cache",
        ".fabric",
        ".quilt",
        "logs",
        "crash-reports",
        "profilekeys",
        "launcher_accounts.json",
    ]
    .iter()
    .any(|excluded| name.eq_ignore_ascii_case(excluded))
}

fn component_version(component: &Component, patches: &Patches) -> Option<String> {
    component
        .version
        .as_deref()
        .filter(|value| !value.is_empty())
        .or_else(|| {
            component
                .cached_version
                .as_deref()
                .filter(|value| !value.is_empty())
        })
        .or_else(|| patches.version(&component.uid))
        .map(str::to_owned)
}

fn is_auxiliary_component(uid: &str, component: &Component, patches: &Patches) -> bool {
    component.dependency_only
        || matches!(
            uid,
            "org.lwjgl"
                | "org.lwjgl3"
                | "net.fabricmc.intermediary"
                | "org.quiltmc.hashed"
                | "net.minecraft.java"
                | "net.adoptium.java"
                | "com.azul.java"
                | "com.ibm.java"
                | "net.minecraft.launchwrapper"
                | "com.mojang.authlib"
        )
        || uid.starts_with("org.multimc.")
        || uid.starts_with("org.prismlauncher.")
        || uid.starts_with("custom.")
        || patches.has(uid)
}

fn add_instance(
    lib: &Library,
    pack: &[u8],
    config: &[u8],
    patches: &Patches,
    fallback_name: Option<&OsStr>,
    reporter: &mut Reporter<'_>,
    transfer: impl FnOnce(&Path, &mut Reporter<'_>) -> Result<()>,
) -> Result<Instance> {
    reporter.check_cancelled()?;
    let pack: Pack = serde_json::from_slice(pack.strip_prefix(b"\xef\xbb\xbf").unwrap_or(pack))
        .context("Некорректный mmc-pack.json сборки Prism")?;
    ensure!(
        pack.format_version == 1,
        "Неизвестный формат сборки Prism: {}",
        pack.format_version
    );
    let mut minecraft = None;
    let mut loader = None;
    for component in pack.components {
        if component.disabled {
            continue;
        }
        let kind = match component.uid.as_str() {
            "net.minecraft" => {
                ensure!(
                    minecraft.is_none(),
                    "В сборке Prism указано несколько версий Minecraft"
                );
                minecraft = Some(
                    component_version(&component, patches)
                        .context("В сборке Prism не указана версия Minecraft")?,
                );
                continue;
            }
            "net.fabricmc.fabric-loader" => LoaderKind::Fabric,
            "net.minecraftforge" => LoaderKind::Forge,
            "net.neoforged" => LoaderKind::Neoforge,
            "org.quiltmc.quilt-loader" => LoaderKind::Quilt,
            uid if is_auxiliary_component(uid, &component, patches) => continue,
            uid => bail!("Неподдерживаемый компонент сборки Prism: {uid}"),
        };
        ensure!(
            loader.is_none(),
            "В сборке Prism указано несколько загрузчиков"
        );
        let version = component_version(&component, patches)
            .context("В сборке Prism не указана версия загрузчика")?;
        identifier(&version).context("Некорректная версия загрузчика в сборке Prism")?;
        loader = Some(Loader { kind, version });
    }
    let minecraft = minecraft
        .filter(|v| !v.is_empty())
        .context("В сборке Prism не указана версия Minecraft")?;
    let config = std::str::from_utf8(config).context("Некорректная кодировка instance.cfg")?;
    let setting = |key| {
        config
            .trim_start_matches('\u{feff}')
            .lines()
            .rev()
            .find_map(|line| {
                let (name, value) = line.split_once('=')?;
                let value = value.trim();
                (name.trim() == key).then_some(
                    value
                        .strip_prefix('"')
                        .and_then(|s| s.strip_suffix('"'))
                        .unwrap_or(value),
                )
            })
    };
    let name = setting("name")
        .and_then(|name| checked_name(name).ok())
        .or_else(|| checked_name(fallback_name?.to_str()?).ok())
        .unwrap_or_else(|| minecraft.clone());
    let memory = setting("OverrideMemory")
        .filter(|value| *value == "1" || value.eq_ignore_ascii_case("true"))
        .and_then(|_| setting("MaxMemAlloc")?.parse().ok());
    let entry = Mojang::new(lib.root())?.entry(&minecraft)?;
    lib.add_prepared(&entry, &name, loader, true, |instance, folder| {
        instance.memory_mib = memory;
        transfer(&folder.join("game"), reporter)
    })
}
