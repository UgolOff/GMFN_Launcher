use anyhow::Result;
use gmfn_launcher::catalog::{CatalogEntry, Mojang, VersionCatalog, VersionFilters};
use gmfn_launcher::content::updates::check_with_progress;
use gmfn_launcher::library::{BannerKind, InstanceSort, Library, NameConflict, RenamePolicy};
use gmfn_launcher::mods;
use gmfn_launcher::wardrobe::{self, Model};
use serde_json::json;
use std::{fs, num::NonZeroU32, thread};
use tempfile::tempdir;
use uuid::Uuid;

fn entry(id: &str, kind: &str) -> CatalogEntry {
    serde_json::from_value(json!({
        "id": id, "type": kind, "releaseTime": "2024-12-03T10:12:57Z",
        "url": "https://piston-meta.mojang.com/example", "sha1": "0".repeat(40)
    }))
    .unwrap()
}

#[test]
fn catalog_filters_are_independent_and_do_not_hide_added_instances() -> Result<()> {
    let dir = tempdir()?;
    let lib = Library::open(dir.path())?;
    let catalog = VersionCatalog {
        versions: vec![
            entry("r", "release"),
            entry("s", "snapshot"),
            entry("b", "old_beta"),
            entry("a", "old_alpha"),
        ],
    };
    let beta = lib.add_instance(catalog.find("b")?, None)?;
    fs::create_dir(dir.path().join("cache"))?;
    fs::write(
        dir.path().join("cache/catalog.json"),
        serde_json::to_vec(&catalog)?,
    )?;
    let offline = Mojang::new(dir.path())?.cached_catalog()?;
    for mask in 0..8 {
        let filters = VersionFilters {
            snapshots: mask & 1 != 0,
            betas: mask & 2 != 0,
            alphas: mask & 4 != 0,
        };
        lib.update_settings(|s| s.filters = filters)?;
        let state = Library::open(dir.path())?.state()?;
        let ids: Vec<_> = offline
            .visible(&state.settings.filters)
            .map(|e| e.id.as_str())
            .collect();
        assert!(ids.contains(&"r"));
        assert_eq!(ids.contains(&"s"), mask & 1 != 0);
        assert_eq!(ids.contains(&"b"), mask & 2 != 0);
        assert_eq!(ids.contains(&"a"), mask & 4 != 0);
        assert_eq!(state.instance(beta.id)?.version_id, "b");
    }
    Ok(())
}

#[test]
fn automatic_update_checks_use_the_creation_default_and_allow_per_instance_changes() -> Result<()> {
    let dir = tempdir()?;
    let lib = Library::open(dir.path())?;
    let version = entry("1.21.4", "release");
    let first = lib.add_instance(&version, Some("Первая"))?;
    lib.update_settings(|settings| settings.check_mod_updates = true)?;
    let second = lib.add_instance(&version, Some("Вторая"))?;
    let state = lib.state()?;
    assert!(!state.instance(first.id)?.checks_mod_updates(&state.settings));
    assert!(state.instance(second.id)?.checks_mod_updates(&state.settings));

    lib.set_mod_update_check(first.id, true)?;
    lib.set_mod_update_check(second.id, false)?;
    lib.update_settings(|settings| settings.check_mod_updates = false)?;
    let reopened = Library::open(dir.path())?;
    let state = reopened.state()?;
    assert!(state.instance(first.id)?.checks_mod_updates(&state.settings));
    assert!(!state.instance(second.id)?.checks_mod_updates(&state.settings));

    let report = check_with_progress(&reopened, second.id, true, |_| {
        panic!("Автоматическая проверка выключена")
    })?;
    assert!(report.updates.is_empty());
    let manual_check_started = std::cell::Cell::new(false);
    check_with_progress(&reopened, second.id, false, |_| manual_check_started.set(true))?;
    assert!(manual_check_started.get());
    Ok(())
}

#[test]
fn cards_with_same_version_keep_independent_worlds_banner_and_memory() -> Result<()> {
    let dir = tempdir()?;
    let lib = Library::open(dir.path().join("Мои сборки"))?;
    let version = entry("1.21.4", "release");
    let a = lib.add_instance(&version, Some("Выживание"))?;
    let b = lib.add_instance(&version, Some("С модами"))?;
    let game = lib.game_dir(a.id)?;
    assert_eq!(game, lib.root().join("instances/Vyzhivanie/game"));
    fs::create_dir(game.join("saves"))?;
    fs::write(game.join("saves/world"), b"first world")?;
    assert!(!lib.game_dir(b.id)?.join("saves/world").exists());
    lib.set_memory(b.id, NonZeroU32::new(6144))?;
    lib.update_settings(|s| s.default_memory_mib = NonZeroU32::new(4096).unwrap())?;
    lib.select(a.id)?;
    lib.rename(a.id, "Новая шапка")?;
    let state = lib.state()?;
    assert_eq!(state.selected_instance, Some(a.id));
    assert_eq!(lib.game_dir(a.id)?, game);
    assert_eq!(
        state
            .instance(a.id)?
            .effective_memory_mib(&state.settings)
            .get(),
        4096
    );
    assert_eq!(
        state
            .instance(b.id)?
            .effective_memory_mib(&state.settings)
            .get(),
        6144
    );
    lib.set_memory(b.id, None)?;
    assert_eq!(
        lib.state()?
            .instance(b.id)?
            .effective_memory_mib(&state.settings)
            .get(),
        4096
    );
    let image = dir.path().join("cover");
    fs::write(&image, b"\x89PNG\r\n\x1a\n")?;
    lib.set_banner(a.id, Some(&image))?;
    fs::write(&image, b"not an image")?;
    assert!(lib.set_banner(a.id, Some(&image)).is_err());
    fs::remove_file(&image)?;
    assert_eq!(lib.banner(a.id)?.unwrap().media_type, "image/png");
    assert!(lib.banner(b.id)?.is_none());
    lib.set_banner(a.id, None)?;
    assert!(lib.banner(a.id)?.is_none());
    Ok(())
}

#[test]
fn colliding_names_get_a_free_number_and_never_take_over_a_folder() -> Result<()> {
    let dir = tempdir()?;
    let lib = Library::open(dir.path())?;
    let version = entry("1.21.4", "release");
    let first = lib.add_instance(&version, Some("Ёж"))?;
    let world = lib.game_dir(first.id)?.join("world");
    fs::write(&world, "first")?;
    let second_name = lib
        .add_instance(&version, Some("YOZH"))
        .unwrap_err()
        .downcast::<NameConflict>()?
        .suggestion;
    assert_eq!(second_name, "YOZH (1)");
    let second = lib.add_instance(&version, Some(&second_name))?;
    assert_eq!(
        lib.game_dir(second.id)?,
        lib.root().join("instances/YOZH (1)/game")
    );
    assert_eq!(
        lib.add_instance(&version, Some("Ёж"))
            .unwrap_err()
            .downcast::<NameConflict>()?
            .suggestion,
        "Ёж (2)"
    );
    assert!(
        lib.rename(second.id, "ЁЖ")
            .unwrap_err()
            .is::<NameConflict>()
    );
    fs::create_dir(dir.path().join("instances/Old Folder"))?;
    assert!(
        lib.add_instance(&version, Some("old folder"))
            .unwrap_err()
            .is::<NameConflict>()
    );
    assert_eq!(fs::read(world)?, b"first");
    let reserved = lib.add_instance(&version, Some("NUL.txt"))?;
    assert_eq!(
        lib.game_dir(reserved.id)?,
        lib.root().join("instances/_NUL.txt/game")
    );
    let long = "щ".repeat(128);
    lib.add_instance(&version, Some(&long))?;
    let numbered = lib
        .add_instance(&version, Some(&long))
        .unwrap_err()
        .downcast::<NameConflict>()?
        .suggestion;
    assert!(numbered.ends_with(" (1)") && numbered.chars().count() <= 128);
    let copy = lib.add_instance(&version, Some(&numbered))?;
    let game = lib.game_dir(copy.id)?;
    let directory = game
        .parent()
        .unwrap()
        .file_name()
        .unwrap()
        .to_str()
        .unwrap();
    assert!(game.is_dir() && directory.ends_with(" (1)"));
    Ok(())
}

#[test]
fn legacy_uuid_worlds_stay_accessible_and_unsafe_directory_names_are_rejected() -> Result<()> {
    let dir = tempdir()?;
    let lib = Library::open(dir.path())?;
    let id = Uuid::new_v4();
    let game = dir
        .path()
        .join("instances")
        .join(id.to_string())
        .join("game");
    fs::create_dir_all(&game)?;
    fs::write(game.join("world"), b"old")?;
    let path = dir.path().join("library.json");
    let mut legacy = json!({"formatVersion":1,"settings":{},"instances":[{"id":id,"name":"Мир","versionId":"1.21.4"}]});
    fs::write(&path, serde_json::to_vec(&legacy)?)?;
    lib.rename(id, "Первый мир")?;
    assert_eq!(fs::read(lib.game_dir(id)?.join("world"))?, b"old");
    let settings = lib.state()?.settings;
    assert!(settings.fullscreen.is_none());
    assert!(settings.discord_rpc);
    lib.update_settings(|s| s.discord_rpc = false)?;
    assert!(!lib.state()?.settings.discord_rpc);
    legacy["instances"][0]["directoryName"] = json!("../outside");
    fs::write(path, serde_json::to_vec(&legacy)?)?;
    assert!(lib.remove_instance(id).is_err());
    assert!(game.exists());
    Ok(())
}

#[test]
fn duplicate_instance_ids_block_removal_before_any_files_change() -> Result<()> {
    let dir = tempdir()?;
    let lib = Library::open(dir.path())?;
    let version = entry("1.21.4", "release");
    let first = lib.add_instance(&version, Some("One"))?;
    let second = lib.add_instance(&version, Some("Two"))?;
    let games = [lib.game_dir(first.id)?, lib.game_dir(second.id)?];
    let path = dir.path().join("library.json");
    let mut state: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
    state["instances"][1]["id"] = json!(first.id);
    let original = serde_json::to_vec(&state)?;
    fs::write(&path, &original)?;

    assert!(lib.remove_instance(first.id).is_err());
    assert_eq!(fs::read(path)?, original);
    assert!(games.iter().all(|game| game.is_dir()));
    Ok(())
}

#[test]
fn removing_an_instance_respects_the_launch_lock_and_preserves_other_files() -> Result<()> {
    let dir = tempdir()?;
    let lib = Library::open(dir.path())?;
    let version = entry("1.21.4", "release");
    let other = lib.add_instance(&version, Some("Другая сборка"))?.id;
    let id = lib.add_instance(&version, Some("Удаляемая сборка"))?.id;
    let game = lib.game_dir(id)?;
    let folder = game.parent().unwrap();
    fs::create_dir(game.join("saves"))?;
    let world = game.join("saves/world");
    fs::write(&world, b"world")?;
    let other_save = lib.game_dir(other)?.join("options.txt");
    fs::write(&other_save, b"settings")?;
    fs::create_dir(dir.path().join("cache"))?;
    let cache = dir.path().join("cache/client.jar");
    fs::write(&cache, b"shared client")?;

    let lock = fs::File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(folder.join("launch.lock"))?;
    lock.lock()?;
    assert!(lib.remove_instance(id).is_err());
    assert_eq!(lib.state()?.selected_instance, Some(id));
    assert_eq!(fs::read(&world)?, b"world");
    drop(lock);

    assert!(lib.remove_instance(id)?.is_none());
    assert!(lib.game_dir(id).is_err());
    assert!(!folder.exists());
    assert_eq!(lib.state()?.selected_instance, Some(other));
    assert_eq!(fs::read(other_save)?, b"settings");
    assert_eq!(fs::read(cache)?, b"shared client");

    // A card can still be removed if its directory was already deleted outside the launcher.
    fs::remove_dir_all(lib.game_dir(other)?.parent().unwrap())?;
    assert!(lib.remove_instance(other)?.is_none());
    let state = lib.state()?;
    assert!(state.instances.is_empty());
    assert_eq!(state.selected_instance, None);
    Ok(())
}

#[test]
fn invalid_edits_leave_existing_profile_and_files_intact() -> Result<()> {
    let dir = tempdir()?;
    let lib = Library::open(dir.path())?;
    assert!(lib.state()?.settings.sync_game_options);
    lib.set_local_nickname(Some(" Night_Player "))?;
    assert!(lib.set_local_nickname(Some("bad/name")).is_err());
    assert!(lib.select(Uuid::new_v4()).is_err());
    assert_eq!(lib.state()?.local_nickname.as_deref(), Some("Night_Player"));
    let path = dir.path().join("library.json");
    let mut future: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
    future["formatVersion"] = json!(3);
    for bytes in [serde_json::to_vec(&future)?, b"broken JSON".to_vec()] {
        fs::write(&path, &bytes)?;
        assert!(lib.add_instance(&entry("1.21.4", "release"), None).is_err());
        assert_eq!(fs::read(&path)?, bytes);
        assert_eq!(fs::read_dir(dir.path().join("instances"))?.count(), 0);
    }
    Ok(())
}

#[test]
fn concurrent_rename_and_mod_mutation_use_the_same_instance_directory() -> Result<()> {
    use std::sync::Barrier;

    let dir = tempdir()?;
    let lib = Library::open(dir.path())?;
    let id = lib
        .add_instance(&entry("1.21.4", "release"), Some("Race profile"))?
        .id;
    fs::create_dir(lib.game_dir(id)?.join("mods"))?;

    for round in 0..12 {
        let old = lib.game_dir(id)?;
        let name = format!("race-{round}.jar");
        fs::write(old.join("mods").join(&name), name.as_bytes())?;
        let barrier = Barrier::new(2);
        let renamed = thread::scope(|scope| -> Result<bool> {
            let mutation = scope.spawn(|| {
                barrier.wait();
                if round % 2 == 0 {
                    mods::set_enabled(&lib, id, &name, false).map(|_| ())
                } else {
                    mods::remove_file(&lib, id, mods::ContentKind::Mod, &name)
                }
            });
            barrier.wait();
            // The folder rename may legitimately be rejected if mutation already holds launch.lock.
            let renamed = lib.rename_with_folder(id, &format!("Race profile {round}"), true).is_ok();
            mutation.join().expect("mod mutation panicked")?;
            Ok(renamed)
        })?;
        let current = lib.game_dir(id)?;
        assert_eq!(current != old, renamed);
        let mods = current.join("mods");
        assert!(!mods.join(&name).exists());
        if round % 2 == 0 {
            assert_eq!(fs::read(mods.join(format!("{name}.disabled")))?, name.as_bytes());
        }
    }
    Ok(())
}

#[cfg(windows)]
#[test]
fn failed_rename_commit_restores_original_instance_directory() -> Result<()> {
    use std::os::windows::fs::OpenOptionsExt;

    let dir = tempdir()?;
    let lib = Library::open(dir.path())?;
    let id = lib
        .add_instance(&entry("1.21.4", "release"), Some("Original"))?
        .id;
    let old = lib.game_dir(id)?;
    fs::create_dir(old.join("mods"))?;
    fs::write(old.join("mods/sample.jar"), b"keep")?;

    // Allow state reads but deny deletion/replacement of the existing JSON during commit.
    let metadata = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(lib.root().join("library.json"))?;
    assert!(lib.rename_with_folder(id, "Renamed", true).is_err());
    drop(metadata);
    assert_eq!(lib.game_dir(id)?, old);
    assert_eq!(fs::read(old.join("mods/sample.jar"))?, b"keep");
    assert!(!lib.root().join("instances/Renamed").exists());
    Ok(())
}

#[test]
fn renamed_instance_mod_operations_never_touch_a_reused_folder() -> Result<()> {
    let dir = tempdir()?;
    let lib = Library::open(dir.path())?;
    let version = entry("1.21.4", "release");
    let id = lib.add_instance(&version, Some("Old folder"))?.id;
    let old = lib.game_dir(id)?;
    let old_mods = old.join("mods");
    fs::create_dir(&old_mods)?;
    fs::write(old_mods.join("sample.jar"), b"original")?;

    lib.rename_with_folder(id, "New folder", true)?;
    let current = lib.game_dir(id)?;
    assert_ne!(old, current);
    let second = lib.add_instance(&version, Some("Old folder"))?.id;
    assert_eq!(lib.game_dir(second)?, old);
    fs::create_dir(&old_mods)?;
    fs::write(old_mods.join("sample.jar"), b"second profile")?;

    let disabled = mods::set_enabled(&lib, id, "sample.jar", false)?;
    assert_eq!(fs::read(current.join("mods").join(&disabled.file_name))?, b"original");
    assert_eq!(fs::read(old_mods.join("sample.jar"))?, b"second profile");
    assert!(!old_mods.join(&disabled.file_name).exists());

    mods::remove_file(&lib, id, mods::ContentKind::Mod, &disabled.file_name)?;
    assert!(!current.join("mods").join(&disabled.file_name).exists());
    assert_eq!(fs::read(old_mods.join("sample.jar"))?, b"second profile");
    Ok(())
}

#[test]
fn toggling_one_instances_mod_preserves_files_and_respects_the_launch_lock() -> Result<()> {
    let dir = tempdir()?;
    let lib = Library::open(dir.path())?;
    let version = entry("1.21.4", "release");
    let first = lib.add_instance(&version, None)?.id;
    let other = lib.add_instance(&version, Some("Другая"))?.id;
    assert!(mods::list(&lib, first)?.is_empty());
    let game = lib.game_dir(first)?;
    let folder = game.join(if cfg!(windows) { "Mods" } else { "mods" });
    fs::create_dir(&folder)?;
    fs::write(folder.join("Карта.JAR"), b"mod contents")?;
    fs::write(folder.join("notes.txt"), b"ignore")?;
    fs::create_dir(folder.join("folder.jar"))?;

    let disabled = mods::set_enabled(&lib, first, "Карта.JAR", false)?;
    assert!(!disabled.enabled);
    assert_eq!(disabled.file_name, "Карта.JAR.disabled");
    assert!(!folder.join("Карта.JAR").exists());
    assert_eq!(fs::read(folder.join(&disabled.file_name))?, b"mod contents");
    assert_eq!(
        mods::set_enabled(&lib, first, "Карта.JAR", false)?.file_name,
        disabled.file_name
    );
    let listed = mods::list(&Library::open(dir.path())?, first)?;
    assert_eq!(listed.len(), 1);
    assert!(!listed[0].enabled);
    assert!(mods::list(&lib, other)?.is_empty());

    fs::write(folder.join("Карта.JAR"), b"another file")?;
    assert!(mods::set_enabled(&lib, first, &disabled.file_name, true).is_err());
    assert_eq!(fs::read(folder.join("Карта.JAR"))?, b"another file");
    assert_eq!(fs::read(folder.join(&disabled.file_name))?, b"mod contents");
    fs::remove_file(folder.join("Карта.JAR"))?;
    assert!(mods::set_enabled(&lib, first, "../some.jar", false).is_err());

    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(game.parent().unwrap().join("launch.lock"))?;
    lock.lock()?;
    assert!(mods::set_enabled(&lib, first, &disabled.file_name, true).is_err());
    // Even an absent content folder must check the launch lock before returning.
    assert!(mods::remove_file(&lib, first, mods::ContentKind::Resourcepack, "missing.zip").is_err());
    assert!(mods::remove_file(&lib, first, mods::ContentKind::Mod, &disabled.file_name).is_err());
    drop(lock);
    assert!(mods::set_enabled(&lib, first, &disabled.file_name, true)?.enabled);
    assert_eq!(fs::read(folder.join("Карта.JAR"))?, b"mod contents");
    assert!(!folder.join(disabled.file_name).exists());
    Ok(())
}

#[test]
fn concurrent_additions_are_not_lost() -> Result<()> {
    let dir = tempdir()?;
    let lib = Library::open(dir.path())?;
    let workers: Vec<_> = (0..8)
        .map(|n| {
            let lib = lib.clone();
            thread::spawn(move || {
                lib.add_instance(&entry("1.21.4", "release"), Some(&format!("Сборка {n}")))
            })
        })
        .collect();
    for worker in workers {
        worker.join().unwrap()?;
    }
    assert_eq!(lib.state()?.instances.len(), 8);
    Ok(())
}

#[test]
fn old_nickname_becomes_a_selectable_profile_and_wardrobe_is_microsoft_only() -> Result<()> {
    let dir = tempdir()?;
    let lib = Library::open(dir.path())?;
    fs::write(
        dir.path().join("library.json"),
        br#"{"formatVersion":1,"settings":{},"instances":[],"selectedInstance":null,"localNickname":"Steve"}"#,
    )?;
    let old = lib.state()?.selected_account.unwrap();
    assert_eq!(old.to_string(), "5627dd98-e6be-3c21-b8a8-e92344183641");
    lib.set_local_nickname(Some("Alex"))?;
    let alex = lib.state()?.selected_account.unwrap();
    assert_ne!(alex, old);
    assert_eq!(lib.state()?.accounts.len(), 2);
    lib.select_account(old)?;
    let mut png = Vec::new();
    png::Encoder::new(&mut png, 64, 32)
        .write_header()?
        .write_image_data(&vec![220; 64 * 32])?;
    assert!(wardrobe::import(&lib, "Invalid", Model::Slim, &png).is_err());
    assert!(wardrobe::import(&lib, "Truncated", Model::Classic, &png[..25]).is_err());
    let skin = wardrobe::import(&lib, "Первый скин", Model::Classic, &png)?;
    assert!(wardrobe::wardrobe(&lib, Some(old)).is_err());
    assert!(wardrobe::apply_skin(&lib, old, Some(skin.id)).is_err());
    assert!(wardrobe::public_skin(&lib, old).is_err());
    let state = Library::open(dir.path())?.state()?;
    assert_eq!(state.local_nickname.as_deref(), Some("Steve"));
    assert_eq!(wardrobe::skin_bytes(&lib, skin.id)?, png);
    let fitting = wardrobe::wardrobe(&lib, None)?;
    assert!(fitting.account.is_none());
    assert!(fitting.skins.iter().any(|s| s.id == skin.id));
    for starter in fitting.skins.iter().filter(|s| s.id != skin.id) {
        let bytes = wardrobe::skin_bytes(&lib, starter.id)?;
        let image = png::Decoder::new(std::io::Cursor::new(bytes)).read_info()?;
        assert_eq!((image.info().width, image.info().height), (64, 64));
        assert!(wardrobe::remove_skin(&lib, starter.id).is_err());
    }
    assert!(fitting.skins.len() >= 3);
    let other = wardrobe::import(&lib, "Второй скин", Model::Classic, &png)?;
    assert!(wardrobe::remove_skin(&lib, skin.id)?.is_none());
    let state = Library::open(dir.path())?.state()?;
    assert_eq!(state.skins.len(), 1);
    assert_eq!(state.skins[0].id, other.id);
    assert!(wardrobe::skin_bytes(&lib, skin.id).is_err());
    lib.remove_account(old)?;
    assert_eq!(lib.state()?.selected_account, Some(alex));
    lib.remove_account(alex)?;
    assert!(lib.state()?.accounts.is_empty());
    Ok(())
}

#[test]
fn separate_banners_folder_renaming_and_interface_settings_work_independently() -> Result<()> {
    let dir = tempdir()?;
    let lib = Library::open(dir.path())?;
    let version = entry("1.21.4", "release");
    let instance = lib.add_instance(&version, Some("Сборка"))?;
    let save = lib.game_dir(instance.id)?.join("saves");
    fs::create_dir(&save)?;
    fs::write(save.join("world"), b"world-data")?;

    let hero = b"\x89PNG\r\n\x1a\nhero";
    let thumb = b"\xff\xd8\xffthumb";
    lib.set_banner_bytes_of(instance.id, BannerKind::Hero, hero)?;
    lib.set_banner_bytes_of(instance.id, BannerKind::Thumbnail, thumb)?;
    assert_eq!(
        lib.banner_of(instance.id, BannerKind::Hero)?
            .unwrap()
            .media_type,
        "image/png"
    );
    assert_eq!(
        lib.banner_of(instance.id, BannerKind::Thumbnail)?
            .unwrap()
            .media_type,
        "image/jpeg"
    );
    lib.set_banner_of(instance.id, BannerKind::Hero, None)?;
    assert!(lib.banner_of(instance.id, BannerKind::Hero)?.is_none());
    assert_eq!(
        fs::read(
            lib.banner_of(instance.id, BannerKind::Thumbnail)?
                .unwrap()
                .path
        )?,
        thumb
    );

    let folder = lib.game_dir(instance.id)?.parent().unwrap().to_path_buf();
    let lock = fs::File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(folder.join("launch.lock"))?;
    lock.lock()?;
    assert!(
        lib.rename_with_folder(instance.id, "Новое имя", true)
            .is_err()
    );
    drop(lock);

    lib.rename_with_folder(instance.id, "Новое имя", true)?;
    let renamed_game = lib.game_dir(instance.id)?;
    assert_eq!(renamed_game, lib.root().join("instances/Novoe imya/game"));
    assert!(!folder.exists());
    assert_eq!(fs::read(renamed_game.join("saves/world"))?, b"world-data");
    assert_eq!(
        fs::read(
            lib.banner_of(instance.id, BannerKind::Thumbnail)?
                .unwrap()
                .path
        )?,
        thumb
    );

    lib.update_settings(|s| {
        s.instance_sort = InstanceSort::Playtime;
        s.rename_policy = RenamePolicy::Never;
    })?;
    let settings = Library::open(dir.path())?.state()?.settings;
    assert_eq!(settings.instance_sort, InstanceSort::Playtime);
    assert_eq!(settings.rename_policy, RenamePolicy::Never);
    Ok(())
}
