use super::*;
use sha2::{Digest, Sha256};
use std::ffi::OsString;
use std::io::Write;
use std::process::Command;
use tempfile::Builder;

pub fn prepare(
    install: &Path,
    offer: &UpdateOffer,
    arguments: &[OsString],
    progress: impl FnMut(Progress),
) -> Result<()> {
    let work = update_directory(install)?;
    let lock = lock_file(&work, UPDATE_LOCK)?;
    ensure!(
        lock_for(&lock, Duration::ZERO)?,
        "Уже выполняется обновление"
    );
    let pending = work.join(PENDING);
    ensure!(
        !pending.try_exists()?,
        "Перезапустите лаунчер, чтобы завершить обновление"
    );
    cleanup(&work);

    let stage = Builder::new().prefix(PREPARE_PREFIX).tempdir_in(&work)?;
    let client = github_client(Duration::from_secs(300))?;
    let release = &offer.release;
    download_changed(install, stage.path(), release, progress, |asset| {
        Ok(client
            .get(offer.index_url.join(&asset.name)?)
            .send()?
            .error_for_status()?)
    })?;
    write_synced(&stage.path().join(INDEX), &release.signed_index)?;
    fs::rename(stage.path(), &pending)?;
    if let Err(error) = spawn_apply(install, &work, arguments) {
        retire(&pending)?;
        return Err(error);
    }
    Ok(())
}

fn download_changed<R: Read>(
    install: &Path,
    stage: &Path,
    release: &Release,
    mut progress: impl FnMut(Progress),
    mut fetch: impl FnMut(&Asset) -> Result<R>,
) -> Result<()> {
    let mut changed = Vec::new();
    for asset in &release.manifest.files {
        if !file_matches(&install.join(&asset.name), asset)? {
            changed.push(asset);
        }
    }
    let mut status = Progress {
        completed: 0,
        total: changed.iter().map(|asset| asset.size).sum(),
    };
    progress(status);
    let mut percent = 0;
    for asset in changed {
        let mut data =
            fetch(asset).with_context(|| format!("Не удалось скачать {}", asset.name))?;
        let mut output = File::create_new(stage.join(&asset.name))?;
        let digest = digest(&mut data, asset.size, |chunk| {
            output.write_all(chunk)?;
            status.completed += chunk.len() as u64;
            let next_percent = status.completed * 100 / status.total;
            if next_percent != percent {
                percent = next_percent;
                progress(status);
            }
            Ok(())
        })
        .with_context(|| format!("Неверный размер {}", asset.name))?;
        ensure!(
            digest.eq_ignore_ascii_case(&asset.sha256),
            "Не совпала контрольная сумма {}",
            asset.name
        );
        output.sync_all()?;
    }
    Ok(())
}

fn digest(
    mut input: impl Read,
    size: u64,
    mut write: impl FnMut(&[u8]) -> io::Result<()>,
) -> Result<String> {
    let mut bytes = 0;
    let mut hasher = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        let read = input.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        bytes += read as u64;
        ensure!(bytes <= size, "Файл больше ожидаемого");
        let chunk = &buffer[..read];
        hasher.update(chunk);
        write(chunk)?;
    }
    ensure!(bytes == size, "Файл скачан не полностью");
    Ok(format!("{:x}", hasher.finalize()))
}

fn regular_file(path: &Path) -> Result<Option<File>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            ensure!(
                metadata.is_file() && !is_reparse_point(path)?,
                "Недопустимый файл: {}",
                path.display()
            );
            Ok(Some(File::open(path)?))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn file_matches(path: &Path, asset: &Asset) -> Result<bool> {
    let Some(file) = regular_file(path)? else {
        return Ok(false);
    };
    Ok(file.metadata()?.len() == asset.size
        && digest(file, asset.size, |_| Ok(()))?.eq_ignore_ascii_case(&asset.sha256))
}

fn files_equal(first: &Path, second: &Path) -> Result<bool> {
    let (Some(first), Some(second)) = (regular_file(first)?, regular_file(second)?) else {
        return Ok(false);
    };
    let size = first.metadata()?.len();
    Ok(size == second.metadata()?.len()
        && digest(first, size, |_| Ok(()))? == digest(second, size, |_| Ok(()))?)
}

fn write_synced(path: &Path, data: &[u8]) -> Result<()> {
    let mut file = File::create_new(path)?;
    file.write_all(data)?;
    Ok(file.sync_all()?)
}

fn copy_synced(from: &Path, to: &Path) -> Result<()> {
    fs::copy(from, to)?;
    Ok(OpenOptions::new().write(true).open(to)?.sync_all()?)
}

pub fn spawn_apply(install: &Path, work: &Path, arguments: &[OsString]) -> Result<()> {
    let stage = Builder::new().prefix(APPLY_PREFIX).tempdir_in(work)?;
    let helper = stage.path().join(STARTER);
    fs::copy(install.join(STARTER), &helper)?;
    Command::new(&helper)
        .arg(APPLY_ARG)
        .args(arguments)
        .spawn()
        .context("Не удалось запустить установку обновления")?;
    let _helper_directory = stage.keep();
    Ok(())
}

pub fn cleanup(work: &Path) {
    if let Ok(entries) = fs::read_dir(work) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with(PREPARE_PREFIX) || name.starts_with(APPLY_PREFIX) {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }
}

fn retire(pending: &Path) -> Result<()> {
    let work = pending.parent().context("Не найдена папка обновлений")?;
    let discard = Builder::new().prefix(PREPARE_PREFIX).tempdir_in(work)?;
    // Hide the finished transaction before deleting it, so an interrupted cleanup cannot trigger rollback.
    fs::rename(pending, discard.path().join(PENDING))?;
    Ok(())
}

// The caller holds the exclusive update and session locks.
pub fn apply(install: &Path, pending: &Path) -> Result<Option<String>> {
    ensure!(
        fs::symlink_metadata(pending)?.is_dir() && !is_reparse_point(pending)?,
        "Недопустимая папка обновления"
    );
    let backups = pending.join("backups");
    let release = read_index(&pending.join(INDEX));
    let installed = installed_release(install);
    if backups.try_exists()? {
        // The signed installed index is replaced last. Until then the backups can restore the old version.
        let committed = matches!((&release, &installed), (Ok(new), Some(local)) if new.signed_index == local.signed_index);
        if !committed {
            rollback(install, pending, &backups)
                .context("Не удалось восстановить предыдущую версию")?;
        }
        retire(pending)?;
        return Ok((!committed)
            .then(|| "Предыдущее обновление было прервано. Старая версия восстановлена.".into()));
    }

    let outcome = release.and_then(|release| {
        if is_newer(&release, installed.as_ref()) {
            apply_files(install, pending, &backups, &release)?;
        }
        Ok(())
    });
    if outcome.is_err() && backups.try_exists()? {
        rollback(install, pending, &backups)
            .context("Не удалось восстановить предыдущую версию")?;
    }
    retire(pending)?;
    Ok(outcome.err().map(|error| format!("{error:#}")))
}

fn apply_files(install: &Path, pending: &Path, backups: &Path, release: &Release) -> Result<()> {
    let mut changed = Vec::new();
    // Replace the bootstrapper last so interrupted updates can be recovered on the next launch.
    for name in ASSETS {
        let asset = release
            .manifest
            .files
            .iter()
            .find(|file| file.name == name)
            .unwrap();
        if !file_matches(&install.join(name), asset)? {
            ensure!(
                file_matches(&pending.join(name), asset)?,
                "Неполное обновление: {name}"
            );
            changed.push(name);
        }
    }
    let preparing = Builder::new().prefix("backup-").tempdir_in(pending)?;
    for name in &changed {
        let original = install.join(name);
        if regular_file(&original)?.is_some() {
            copy_synced(&original, &preparing.path().join(name))?;
        } else {
            write_synced(&preparing.path().join(format!("{name}.missing")), &[])?;
        }
    }
    let index_to_install = pending.join("commit.json");
    write_synced(&index_to_install, &release.signed_index)?;
    fs::rename(preparing.path(), backups)?;
    for name in changed {
        replace(&pending.join(name), &install.join(name))
            .with_context(|| format!("Не удалось заменить {name}"))?;
    }
    replace(&index_to_install, &install.join(INDEX))?;
    Ok(())
}

fn rollback(install: &Path, pending: &Path, backups: &Path) -> Result<()> {
    ensure!(
        fs::symlink_metadata(backups)?.is_dir() && !is_reparse_point(backups)?,
        "Недопустимая папка копий"
    );
    let staging = Builder::new().prefix("restore-").tempdir_in(pending)?;
    for name in ASSETS {
        let backup = backups.join(name);
        let destination = install.join(name);
        if regular_file(&backup)?.is_some() && !files_equal(&backup, &destination)? {
            let restore = staging.path().join(name);
            copy_synced(&backup, &restore)?;
            replace(&restore, &destination)?;
        } else if backups.join(format!("{name}.missing")).try_exists()?
            && regular_file(&destination)?.is_some()
        {
            fs::remove_file(destination)?;
        }
    }
    Ok(())
}

fn replace(from: &Path, to: &Path) -> io::Result<()> {
    // Windows may still be unloading the executable just after its file lock is released.
    let deadline = Instant::now() + Duration::from_secs(1);
    loop {
        match fs::rename(from, to) {
            Err(error)
                if matches!(error.raw_os_error(), Some(5 | 32)) && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(50));
            }
            result => return result,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    use serde_json::json;

    fn release(version: &str, build: Option<u32>) -> Release {
        let signing_key = SigningKey::from_bytes(&[42; 32]);
        let files = ASSETS.map(|name| {
            json!({ "name": name, "size": 3, "sha256": format!("{:x}", Sha256::digest(b"new")) })
        });
        let mut manifest = json!({ "version": version, "files": files });
        if let Some(build) = build {
            manifest["build"] = json!(build);
        }
        let payload = serde_json::to_vec(&manifest).unwrap();
        let signature = signing_key.sign(&payload);
        let mut envelope = json!({ "payload": STANDARD.encode(&payload), "signature": STANDARD.encode(signature.to_bytes()) });
        let valid = verify_with_key(
            serde_json::to_vec(&envelope).unwrap(),
            &signing_key.verifying_key(),
        )
        .unwrap();
        envelope["payload"] = json!(STANDARD.encode(b"{}"));
        assert!(
            verify_with_key(
                serde_json::to_vec(&envelope).unwrap(),
                &signing_key.verifying_key()
            )
            .is_err()
        );
        valid
    }

    #[test]
    fn newer_build_is_offered_without_bumping_the_program_version() {
        let legacy = release("0.1.3", None);
        let first = release("0.1.3", Some(1));
        let latest = release("0.1.3", Some(2));
        let older_version = release("0.1.2", Some(99));
        let next_version = release("0.1.4", Some(1));
        let current = &legacy.manifest.version;

        assert_eq!(legacy.manifest.build, 0);
        assert!(should_offer(&first, current, Some(&legacy)));
        assert!(should_offer(&latest, current, Some(&first)));
        assert!(!should_offer(&latest, current, Some(&latest)));
        assert!(!should_offer(&first, current, Some(&latest)));
        assert!(!should_offer(&latest, current, None));
        assert!(!should_offer(&older_version, current, Some(&older_version)));
        assert!(should_offer(&next_version, current, Some(&latest)));
        assert!(!is_newer(&older_version, Some(&latest)));
        assert!(is_newer(&latest, Some(&first)));
    }

    #[test]
    fn downloads_and_replaces_only_the_changed_file() {
        let install = tempfile::tempdir().unwrap();
        let install = install.path();
        let pending = install.join("pending");
        fs::create_dir(&pending).unwrap();
        fs::write(install.join(DESKTOP), b"old").unwrap();
        fs::write(install.join(STARTER), b"new").unwrap();
        fs::write(install.join(DLL), b"new").unwrap();
        fs::write(install.join("your-file.txt"), b"keep").unwrap();
        let before = fs::metadata(install.join(DLL)).unwrap().modified().unwrap();
        let release = release("9.0.0", None);
        assert!(is_newer(&release, None));
        assert!(!is_newer(&release, Some(&release)));

        let mut requests = Vec::new();
        let mut transferred = 0;
        let mut fetch = |asset: &Asset| {
            requests.push(asset.name.clone());
            Ok(&b"new"[..])
        };
        download_changed(
            install,
            &pending,
            &release,
            |status| transferred = status.completed,
            &mut fetch,
        )
        .unwrap();
        assert_eq!(requests, [DESKTOP]);
        assert_eq!(transferred, 3);
        assert_eq!(fs::read(install.join(DESKTOP)).unwrap(), b"old");
        apply_files(install, &pending, &pending.join("backups"), &release).unwrap();
        assert_eq!(fs::read(install.join(DESKTOP)).unwrap(), b"new");
        assert_eq!(fs::read(install.join("your-file.txt")).unwrap(), b"keep");
        assert_eq!(
            fs::metadata(install.join(DLL)).unwrap().modified().unwrap(),
            before
        );
        assert!(!pending.join("backups").join(DLL).exists());
    }

    #[test]
    fn refuses_corrupt_download_and_restores_an_interrupted_swap() {
        let install = tempfile::tempdir().unwrap();
        let install = install.path();
        let pending = install.join("pending");
        fs::create_dir(&pending).unwrap();
        fs::write(install.join(DESKTOP), b"old").unwrap();
        let release = release("9.0.0", None);
        assert!(
            download_changed(install, &pending, &release, |_| {}, |_| Ok(&b"bad"[..])).is_err()
        );
        assert_eq!(fs::read(install.join(DESKTOP)).unwrap(), b"old");

        let backups = pending.join("backups");
        fs::create_dir(&backups).unwrap();
        fs::write(backups.join(DLL), b"old dll").unwrap();
        fs::write(backups.join(format!("{STARTER}.missing")), []).unwrap();
        fs::write(install.join(DLL), b"new dll").unwrap();
        fs::write(install.join(STARTER), b"new starter").unwrap();
        assert!(apply(install, &pending).unwrap().is_some());
        assert_eq!(fs::read(install.join(DLL)).unwrap(), b"old dll");
        assert!(!install.join(STARTER).exists());
        assert!(!pending.exists());
    }
}
