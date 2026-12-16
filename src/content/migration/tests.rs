use super::*;
use serde_json::json;
use std::num::NonZeroU32;

fn entry(id: &str) -> Result<CatalogEntry> {
    Ok(serde_json::from_value(json!({
        "id": id, "type": "release", "releaseTime": "2024-12-03",
        "url": "https://piston-meta.mojang.com/example", "sha1": "0".repeat(40),
    }))?)
}

#[test]
fn copies_game_data_and_reports_mods_incompatible_with_vanilla() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let lib = Library::open(temp.path())?;
    let old = entry("1.21.4")?;
    let new = entry("1.21.5")?;
    fs::create_dir_all(lib.root().join("cache"))?;
    serde_json::to_writer(
        File::create(lib.root().join("cache/catalog.json"))?,
        &json!({ "versions": [&old, &new] }),
    )?;
    let source = lib.add_with_loader(
        &old,
        Some("Выживание"),
        Some(Loader {
            kind: LoaderKind::Fabric,
            version: "0.16.10".into(),
        }),
    )?;
    lib.set_memory(source.id, NonZeroU32::new(4096))?;
    let banner = b"\x89PNG\r\n\x1a\n";
    lib.set_banner_bytes(source.id, banner)?;
    let game = lib.game_dir(source.id)?;
    for name in ["saves/world", "mods", "coremods", "resourcepacks"] {
        fs::create_dir_all(game.join(name))?;
    }
    for (path, data) in [
        ("saves/world/level.dat", "world"),
        ("options.txt", "options"),
        ("mods/catalog.jar", "catalog"),
        ("mods/local.jar.disabled", "local"),
        ("coremods/old.jar", "old loader"),
        ("resourcepacks/pack.zip", "pack"),
    ] {
        fs::write(game.join(path), data)?;
    }
    serde_json::to_writer(
        File::create(game.with_file_name("content.json"))?,
        &json!({
            "Modrinth:mod:catalog": "catalog.jar", "Modrinth:resourcepack:pack": "pack.zip"
        }),
    )?;

    let (_, lock) = lib.lock_instance(source.id)?;
    assert!(migrate(&lib, source.id, &new.id, None, None, |_| {}).is_err());
    drop(lock);
    assert!(
        migrate(
            &lib,
            source.id,
            &old.id,
            Some(LoaderKind::Fabric),
            None,
            |_| {}
        )
        .is_err()
    );
    let result = migrate(&lib, source.id, &new.id, None, None, |_| {})?;
    let id = result.instance.id;
    let state = lib.state()?;
    let target = lib.game_dir(id)?;
    assert_eq!(state.instances.len(), 2);
    assert_eq!(state.selected_instance, Some(id));
    assert_eq!(state.instance(source.id)?.version_id, old.id);
    assert_eq!(result.instance.version_id, new.id);
    assert!(result.instance.loader.is_none());
    assert_eq!(result.instance.memory_mib, NonZeroU32::new(4096));
    assert_eq!(result.instance.name, "Выживание (1)");
    assert_eq!(fs::read(lib.banner(id)?.unwrap().path)?, banner);
    assert_eq!(fs::read(target.join("options.txt"))?, b"options");
    assert_eq!(fs::read(target.join("saves/world/level.dat"))?, b"world");
    fs::write(target.join("saves/world/level.dat"), b"new world")?;
    assert_eq!(fs::read(game.join("saves/world/level.dat"))?, b"world");
    assert_eq!(fs::read(game.join("mods/catalog.jar"))?, b"catalog");
    assert!(!target.join("mods").exists());
    assert!(!target.join("coremods").exists());
    assert_eq!(fs::read(target.join("resourcepacks/pack.zip"))?, b"pack");
    let index = read_index(target.parent().unwrap())?;
    assert_eq!(
        index.keys().collect::<Vec<_>>(),
        ["Modrinth:resourcepack:pack"]
    );
    assert_eq!(result.transferred, 0);
    assert_eq!(
        result
            .skipped
            .iter()
            .map(|file| file.name.as_str())
            .collect::<Vec<_>>(),
        ["catalog.jar", "local.jar.disabled"]
    );
    assert!(
        result
            .skipped
            .iter()
            .all(|file| file.reason.contains("Vanilla"))
    );
    Ok(())
}

#[test]
fn a_failed_copy_does_not_publish_a_new_instance() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let lib = Library::open(temp.path())?;
    let source = lib.add_instance(&entry("1.21.4")?, None)?;
    let game = lib.game_dir(source.id)?;
    fs::remove_dir(&game)?;
    fs::write(&game, b"a file where the game folder should be")?;
    assert!(
        migrate_prepared(
            &lib,
            &source,
            game.parent().unwrap(),
            &entry("1.21.5")?,
            None,
            None,
            &|_| {}
        )
        .is_err()
    );
    assert_eq!(lib.state()?.instances.len(), 1);
    assert_eq!(fs::read_dir(lib.root().join("instances"))?.count(), 1);
    assert_eq!(fs::read(game)?, b"a file where the game folder should be");
    Ok(())
}

fn download(source: Source, project: &str, name: &str, bytes: &[u8]) -> Download {
    Download {
        date: String::new(),
        source,
        kind: ContentKind::Mod,
        project: project.into(),
        version: "target".into(),
        name: name.into(),
        card: ProjectCard::default(),
        artifact: Artifact {
            size: bytes.len() as u64,
            sha1: format!("{:x}", Sha1::digest(bytes)),
            url: format!("https://{}/{name}", cdn_hosts(source)[0]),
        },
        sha512: None,
        required: vec![],
        optional: vec![],
        conflicts: vec![],
    }
}

#[test]
fn only_complete_nonconflicting_dependency_trees_are_written() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let lib = Library::open(temp.path())?;
    let mut plan = Plan::default();
    let mut main = download(Source::Modrinth, "main", "target.jar", b"main");
    main.required
        .push((Some("dep".into()), Some("target".into())));
    let files = resolve_with(vec![main], HashMap::new(), |project, pin| {
        assert_eq!((project, pin), (Some("dep"), Some("target")));
        Ok(download(Source::Modrinth, "dep", "dep.jar", b"dep"))
    })?
    .0;
    merge_tree(&mut plan.files, Source::Modrinth, files, true)?;
    let conflicting = vec![
        download(Source::Curseforge, "10", "another.jar", b"another"),
        download(Source::Curseforge, "11", "DEP.jar", b"wrong"),
    ];
    assert!(merge_tree(&mut plan.files, Source::Curseforge, conflicting, true).is_err());
    assert_eq!(plan.files.len(), 2);
    merge_tree(
        &mut plan.files,
        Source::Curseforge,
        vec![
            download(Source::Curseforge, "12", "dep-mirror.jar", b"dep"),
            download(Source::Curseforge, "13", "optional.jar", b"optional"),
        ],
        false,
    )?;
    let cache = lib.root().join("cache/content");
    fs::create_dir_all(&cache)?;
    for bytes in [b"main".as_slice(), b"dep", b"optional"] {
        fs::write(cache.join(format!("{:x}", Sha1::digest(bytes))), bytes)?;
    }
    let game = lib.root().join("test-game");
    let mut index = ContentIndex::new();
    write_plan(&lib, &game, plan, &mut index, &|_| {})?;
    assert_eq!(fs::read(game.join("mods/target.jar"))?, b"main");
    assert_eq!(fs::read(game.join("mods/dep.jar"))?, b"dep");
    assert_eq!(
        fs::read(game.join("mods/optional.jar.disabled"))?,
        b"optional"
    );
    assert_eq!(fs::read_dir(game.join("mods"))?.count(), 3);
    assert_eq!(index["Curseforge:mod:12"].name(), "dep.jar");
    Ok(())
}

#[test]
fn a_pinned_dependency_replaces_the_default_for_an_earlier_mod() -> Result<()> {
    let source = Source::Modrinth;
    let mut plan = Plan::default();
    let lookup = |project: Option<&str>, pin: Option<&str>| {
        let mut file = match (project, pin) {
            (Some("library"), None | Some("latest")) => {
                let mut file = download(source, "library", "latest.jar", b"latest");
                file.version = "latest".into();
                file.required.push((Some("new-helper".into()), None));
                file
            }
            (Some("library") | None, Some("target")) => {
                download(source, "library", "required.jar", b"required")
            }
            (Some(project), None) => download(source, project, &format!("{project}.jar"), b"mod"),
            _ => bail!("Unexpected request for {project:?} {pin:?}"),
        };
        match file.project.as_str() {
            "main" => file.required.push((None, Some("target".into()))),
            "conflict" => file
                .required
                .push((Some("library".into()), Some("latest".into()))),
            _ => (),
        }
        Ok(file)
    };
    plan.add_project(source, "library".into(), true, lookup)?;
    assert!(plan.files.contains_key(&(source, "new-helper".into())));
    plan.add_project(source, "main".into(), true, lookup)?;
    assert!(
        plan.add_project(source, "conflict".into(), true, lookup)
            .is_err()
    );
    assert!(
        plan.add_project(source, "conflict".into(), false, lookup)
            .is_err()
    );
    assert_eq!(plan.files.len(), 2);
    assert_eq!(
        plan.files[&(source, "library".into())].0.name,
        "required.jar"
    );
    assert!(plan.files[&(source, "main".into())].1);
    Ok(())
}

#[test]
fn curseforge_fingerprint_uses_normalized_bytes_and_verifies_the_full_sha1() -> Result<()> {
    let sample = b"a bc\rde\nf\tg";
    let (hash, sha1) = curse_fingerprint(io::Cursor::new(sample), sample.len() as u64)?;
    assert_eq!(hash, 184_182_053);
    assert_eq!(sha1, "423fe31f466e3a455f61a2c5c974ad1dd338c58d");
    assert!(curse_fingerprint(io::Cursor::new(sample), 5).is_err());
    Ok(())
}
