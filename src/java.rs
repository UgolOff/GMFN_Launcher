use crate::catalog::{Artifact, JavaRequirement, Mojang};
use crate::install::{Report, batch};
use crate::storage::{lock_file, relative, replace_file};
use anyhow::{Context, Result, bail, ensure};
use object::read::macho::{FatArch, MachOFatFile32, MachOFatFile64};
use object::{Architecture, FileKind, Object, read::ReadCache};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::env;
use std::fs::{self, File};
use std::io::BufReader;
use std::path::{Path, PathBuf};

/// Prefer the launcher's runtime, then JAVA_HOME, then Java installations on PATH.
/// Read the JDK/JRE release file rather than executing candidates just to render a card.
pub fn find_compatible(data_root: &Path, required: &JavaRequirement) -> Result<Option<PathBuf>> {
    ensure!(
        !required.component.is_empty()
            && required
                .component
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')),
        "Некорректное имя среды Java в манифесте"
    );
    let managed = data_root.join("runtimes").join(&required.component);
    let mut bins = Vec::new();
    if !managed.join(".installing").try_exists()? {
        bins.push(managed_bin(&managed));
    }
    if let Some(home) = env::var_os("JAVA_HOME") {
        bins.push(PathBuf::from(home).join("bin"));
    }
    if let Some(path) = env::var_os("PATH") {
        bins.extend(env::split_paths(&path));
    }
    Ok(bins
        .iter()
        .filter(|bin| bin.is_absolute())
        .find_map(|bin| compatible_in(bin, required.major_version)))
}

fn managed_bin(root: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        root.join("jre.bundle/Contents/Home/bin")
    } else {
        root.join("bin")
    }
}

const RUNTIMES: &str = "https://piston-meta.mojang.com/v1/products/java-runtime/2ec0cc96c44e5a76b9c8b7c39df7210883d12871/all.json";

#[derive(Deserialize)]
struct RuntimeVersion {
    manifest: Artifact,
}

#[derive(Deserialize)]
struct RuntimeManifest {
    files: BTreeMap<String, RuntimeFile>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum RuntimeFile {
    Directory,
    File {
        downloads: RawDownload,
        executable: bool,
    },
    Link {
        target: String,
    },
}

#[derive(Deserialize)]
struct RawDownload {
    raw: Artifact,
}

impl Mojang {
    pub(crate) fn runtime(
        &self,
        data_root: &Path,
        required: &JavaRequirement,
        report: &Report<'_>,
    ) -> Result<PathBuf> {
        if let Some(java) = find_compatible(data_root, required)? {
            return Ok(java);
        }
        let platform = match (env::consts::OS, env::consts::ARCH) {
            ("windows", "x86_64") => "windows-x64",
            ("windows", "x86") => "windows-x86",
            ("windows", "aarch64") => "windows-arm64",
            ("linux", "x86_64") => "linux",
            ("linux", "x86") => "linux-i386",
            ("macos", "aarch64") => "mac-os-arm64",
            ("macos", "x86_64") => "mac-os",
            (os, arch) => bail!(
                "Установите Java {} для {os}/{arch}: Mojang не публикует среду для этой платформы",
                required.major_version
            ),
        };
        let root = data_root.join("runtimes").join(&required.component);
        fs::create_dir_all(&root)?;
        let lock = lock_file(&root.join("install.lock"))?;
        lock.lock()?;
        if let Some(java) = find_compatible(data_root, required)? {
            return Ok(java);
        }
        let pending = root.join(".installing");
        // Persist the exact manifest before the first Java file; resume even if the runtime index changes.
        let manifest: Artifact = if pending.try_exists()? {
            serde_json::from_reader(File::open(&pending)?)?
        } else {
            let mut index: BTreeMap<String, BTreeMap<String, Vec<RuntimeVersion>>> =
                self.json(RUNTIMES)?;
            let file = index
                .get_mut(platform)
                .and_then(|p| p.remove(&required.component))
                .and_then(|versions| versions.into_iter().next())
                .with_context(|| {
                    format!("Mojang не предлагает {} для {platform}", required.component)
                })?
                .manifest;
            replace_file(&pending, |out| Ok(serde_json::to_writer(out, &file)?))?;
            file
        };
        let manifest_path = root.join("manifest.json");
        self.download(&manifest, &manifest_path)?;
        let manifest: RuntimeManifest =
            serde_json::from_reader(BufReader::new(File::open(manifest_path)?))?;
        let files: Vec<_> = manifest.files.iter().collect();
        batch(
            "Установка Java",
            &files,
            report,
            |(name, entry)| {
                let path = root.join(relative(name)?);
                match entry {
                    RuntimeFile::Directory => fs::create_dir_all(path)?,
                    RuntimeFile::File {
                        downloads,
                        executable,
                    } => {
                        self.download(&downloads.raw, &path)?;
                        if *executable {
                            make_executable(&path)?;
                        }
                    }
                    RuntimeFile::Link { .. } => (),
                }
                Ok(())
            },
        )?;
        for (name, entry) in files {
            if let RuntimeFile::Link { target } = entry {
                install_link(&root, &root.join(relative(name)?), target)?;
            }
        }
        let java = compatible_in(&managed_bin(&root), required.major_version)
            .context("Установленная Java не соответствует версии или архитектуре игры")?;
        fs::remove_file(pending)?;
        Ok(java)
    }
}

fn make_executable(_path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(_path, fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

fn install_link(root: &Path, path: &Path, target: &str) -> Result<()> {
    let parent = path.parent().context("У ссылки Java нет папки")?;
    let source = parent.join(target).canonicalize()?;
    ensure!(
        source.starts_with(root.canonicalize()?),
        "Ссылка за пределы папки Java"
    );
    if path.canonicalize().is_ok_and(|p| p == source) {
        return Ok(());
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, path)?;
    #[cfg(not(unix))]
    fs::copy(source, path)?;
    Ok(())
}

fn compatible_in(bin: &Path, major: u32) -> Option<PathBuf> {
    let executable = bin.join(if cfg!(windows) { "java.exe" } else { "java" });
    let java = fs::canonicalize(&executable).ok()?;
    if !java.is_file() {
        return None;
    }
    let home = java.parent()?.parent()?;
    // Java 8 JDKs can also contain a nested jre/bin with the metadata at the JDK root.
    let release = fs::read_to_string(home.join("release"))
        .or_else(|e| {
            if home.ends_with("jre") {
                fs::read_to_string(home.parent().unwrap_or(home).join("release"))
            } else {
                Err(e)
            }
        })
        .ok()?;
    if java_major(&release)? != major {
        return None;
    }
    let compatible = match property(&release, "OS_ARCH") {
        Some("amd64" | "x86_64") => env::consts::ARCH == "x86_64",
        Some("i386" | "i686" | "x86") => env::consts::ARCH == "x86",
        Some("arm64" | "aarch64") => env::consts::ARCH == "aarch64",
        Some(other) => env::consts::ARCH == other,
        // jlink images (including Mojang's Java 21) may only list JAVA_VERSION and MODULES.
        None => executable_matches_host(&java)?,
    };
    compatible.then_some(java)
}

fn executable_matches_host(path: &Path) -> Option<bool> {
    let host = match env::consts::ARCH {
        "x86_64" => Architecture::X86_64,
        "x86" => Architecture::I386,
        "aarch64" => Architecture::Aarch64,
        "arm" => Architecture::Arm,
        _ => return None,
    };
    let file = ReadCache::new(File::open(path).ok()?);
    Some(match FileKind::parse(&file).ok()? {
        FileKind::MachOFat32 => MachOFatFile32::parse(&file)
            .ok()?
            .arches()
            .iter()
            .any(|a| a.architecture() == host),
        FileKind::MachOFat64 => MachOFatFile64::parse(&file)
            .ok()?
            .arches()
            .iter()
            .any(|a| a.architecture() == host),
        _ => object::File::parse(&file).ok()?.architecture() == host,
    })
}

fn property<'a>(release: &'a str, key: &str) -> Option<&'a str> {
    release
        .lines()
        .filter_map(|line| line.split_once('='))
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v.trim().trim_matches('"'))
}

fn java_major(release: &str) -> Option<u32> {
    let value = property(release, "JAVA_VERSION")?;
    let value = value.strip_prefix("1.").unwrap_or(value);
    value
        .split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha1::{Digest, Sha1};

    #[test]
    fn interrupted_runtime_is_visible_only_after_all_files_verify() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let required = JavaRequirement {
            component: "test-runtime".into(),
            major_version: 222,
        };
        let root = dir.path().join("runtimes/test-runtime");
        let bin = managed_bin(&root);
        fs::create_dir_all(&bin)?;
        fs::write(
            bin.join(if cfg!(windows) { "java.exe" } else { "java" }),
            [],
        )?;
        fs::write(
            bin.parent().unwrap().join("release"),
            format!("JAVA_VERSION=222\nOS_ARCH={}", env::consts::ARCH),
        )?;
        let descriptor = |data: &[u8]| {
            serde_json::json!({
                "url": "https://example.invalid/offline", "size": data.len(), "sha1": format!("{:x}", Sha1::digest(data))
            })
        };
        let bytes = serde_json::to_vec(&serde_json::json!({"files": {
            "lib/modules": {"type": "file", "executable": false, "downloads": {"raw": descriptor(b"complete")}}
        }}))?;
        fs::write(
            root.join(".installing"),
            serde_json::to_vec(&descriptor(&bytes))?,
        )?;
        fs::write(root.join("manifest.json"), bytes)?;
        fs::create_dir_all(root.join("lib"))?;
        fs::write(root.join("lib/modules"), b"broken")?;
        let mojang = Mojang::new(dir.path())?;
        assert!(find_compatible(dir.path(), &required)?.is_none());
        assert!(mojang.runtime(dir.path(), &required, &|_| {}).is_err());
        assert!(root.join(".installing").is_file());
        fs::write(root.join("lib/modules"), b"complete")?;
        let java = mojang.runtime(dir.path(), &required, &|_| {})?;
        assert!(!root.join(".installing").exists());
        assert_eq!(find_compatible(dir.path(), &required)?, Some(java));
        Ok(())
    }

    #[test]
    fn reads_legacy_and_modern_versions_without_running_java() -> Result<()> {
        assert_eq!(executable_matches_host(&env::current_exe()?), Some(true));
        assert_eq!(java_major("JAVA_VERSION=\"1.8.0_442\""), Some(8));
        assert_eq!(java_major("JAVA_VERSION=\"25-ea+12\""), Some(25));
        assert_eq!(java_major("OTHER=\"21\""), None);
        let temp = tempfile::tempdir()?;
        let bin = temp.path().join("bin");
        fs::create_dir(&bin)?;
        fs::write(
            bin.join(if cfg!(windows) { "java.exe" } else { "java" }),
            [],
        )?;
        fs::write(
            temp.path().join("release"),
            format!("JAVA_VERSION=\"17.0.1\"\nOS_ARCH=\"{}\"", env::consts::ARCH),
        )?;
        assert!(compatible_in(&bin, 17).is_some());
        assert!(compatible_in(&bin, 21).is_none());
        fs::write(
            temp.path().join("release"),
            "JAVA_VERSION=\"17.0.1\"\nOS_ARCH=\"other\"",
        )?;
        assert!(compatible_in(&bin, 17).is_none());
        Ok(())
    }
}
