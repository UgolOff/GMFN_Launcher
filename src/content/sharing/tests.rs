use super::*;
use crate::catalog::{CatalogEntry, VersionCatalog};
use crate::loaders::LoaderKind;
use serde_json::json;

fn prepare_catalog(lib: &Library) -> Result<CatalogEntry> {
    let entry: CatalogEntry = serde_json::from_value(
        json!({"id":"1.21.4", "type":"release", "releaseTime":"2024-12-03", "url":"https://piston-meta.mojang.com/example", "sha1":"0".repeat(40)}),
    )?;
    let catalog = VersionCatalog {
        versions: vec![entry.clone()],
    };
    replace_file(&lib.root().join("cache/catalog.json"), |f| {
        Ok(serde_json::to_writer(f, &catalog)?)
    })?;
    Ok(entry)
}

fn encode(bytes: &[u8]) -> Result<String> {
    let mut zip = ZlibEncoder::new(Vec::new(), Compression::default());
    zip.write_all(bytes)?;
    Ok(format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(zip.finish()?)))
}

#[test]
fn preview_only_accepts_a_complete_bounded_manifest() -> Result<()> {
    let mut manifest = json!({"name":"Сборка", "minecraft":"1.21.4", "loader":null, "files":[]});
    let link = encode(&serde_json::to_vec(&manifest)?)?;
    assert_eq!(preview(&link)?.minecraft, "1.21.4");
    assert!(preview(&link.replace("gmfn://pack/", "https://example.org/")).is_err());
    let mut compressed = URL_SAFE_NO_PAD.decode(&link[PREFIX.len()..])?;
    compressed.pop();
    assert!(preview(&format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(compressed))).is_err());
    assert!(preview(&encode(&vec![b' '; MAX_JSON + 1])?).is_err());
    let file = json!({"kind":"shader", "name":"pack.zip", "size":1, "sha512":"a".repeat(128)});
    manifest["files"] = json!([file, file]);
    assert!(preview(&encode(&serde_json::to_vec(&manifest)?)?).is_err());
    manifest["files"] = json!([file]);
    manifest["files"][0]["name"] = "../pack.zip".into();
    assert!(preview(&encode(&serde_json::to_vec(&manifest)?)?).is_err());
    manifest["files"][0] = file;
    manifest["files"][0]["url"] = "https://example.org/file".into();
    assert!(preview(&encode(&serde_json::to_vec(&manifest)?)?).is_err());
    Ok(())
}

#[test]
fn local_import_is_separate_and_a_failed_copy_leaves_no_card_or_directory() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let lib = Library::open(temp.path())?;
    let entry = prepare_catalog(&lib)?;
    let original = lib.add_instance(&entry, Some("Друзья"))?;
    let unused = lib.game_dir(original.id)?.join("mods");
    fs::create_dir(&unused)?;
    fs::write(unused.join("ignored-by-vanilla.jar"), b"unused")?;
    assert!(preview(&export(&lib, original.id)?)?.files.is_empty());
    let input = temp.path().join("download.zip");
    let digest = format!("{:x}", Sha512::digest(b"pack"));
    let link = Pack {
        name: original.name.clone(),
        minecraft: entry.id,
        loader: None,
        files: vec![SharedFile {
            kind: ContentKind::Resourcepack,
            name: "pack.zip".into(),
            size: 4,
            sha512: digest,
            pin: None,
        }],
    }
    .link()?;
    fs::write(&input, b"fake")?;
    assert!(import(&lib, &link, std::slice::from_ref(&input)).is_err());
    assert_eq!(lib.state()?.selected_instance, Some(original.id));
    assert_eq!(fs::read_dir(temp.path().join("instances"))?.count(), 1);
    fs::write(&input, b"pack")?;
    let imported = import(&lib, &link, &[input])?;
    assert_ne!(imported.id, original.id);
    assert_eq!(imported.name, "Друзья (1)");
    assert_eq!(
        fs::read(lib.game_dir(imported.id)?.join("resourcepacks/pack.zip"))?,
        b"pack"
    );
    assert!(!lib.game_dir(original.id)?.join("resourcepacks").exists());
    Ok(())
}

#[test]
fn filenames_never_grant_trust_and_changed_bytes_require_a_new_decision() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let lib = Library::open(temp.path())?;
    let entry = prepare_catalog(&lib)?;
    let build = lib.add_with_loader(
        &entry,
        None,
        Some(Loader {
            kind: LoaderKind::Fabric,
            version: "0.16.10".into(),
        }),
    )?;
    let game = lib.game_dir(build.id)?;
    let root = game.parent().unwrap();
    let mods = game.join("mods");
    fs::create_dir(&mods)?;
    let path = mods.join("manual.jar");
    fs::write(&path, b"one")?;
    fs::write(
        root.join("content.json"),
        r#"{"Modrinth:mod:example":"manual.jar"}"#,
    )?;
    assert!(check_before_launch(&lib, build.id, root).is_err());
    let hash = format!("{:x}", Sha512::digest(b"one"));
    trust_mod(&lib, build.id, "manual.jar", &hash)?;
    check_before_launch(&lib, build.id, root)?;
    fs::write(&path, b"two")?;
    assert!(check_before_launch(&lib, build.id, root).is_err());
    assert!(trust_mod(&lib, build.id, "manual.jar", &hash).is_err());
    fs::write(
        root.join("content.json"),
        serde_json::to_vec(
            &json!({"Modrinth:mod:example":{"name":"manual.jar","version":"v1","sha512":hash}}),
        )?,
    )?;
    let review = serde_json::to_value(review_mods(&lib, build.id)?)?;
    assert_eq!(review[0]["changed"], true);
    assert!(export(&lib, build.id).is_err());
    crate::mods::set_enabled(&lib, build.id, "manual.jar", false)?;
    assert!(preview(&export(&lib, build.id)?)?.files.is_empty());
    check_before_launch(&lib, build.id, root)?;
    Ok(())
}

#[test]
#[ignore = "uses the public Fabric and Modrinth APIs and downloads Iris and Sodium"]
fn friends_import_exact_versions_and_never_inherit_manual_trust() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let sender = Library::open(temp.path().join("sender"))?;
    let receiver = Library::open(temp.path().join("receiver"))?;
    let entry = prepare_catalog(&sender)?;
    prepare_catalog(&receiver)?;
    let build = sender.add_with_loader(
        &entry,
        None,
        Some(Loader {
            kind: LoaderKind::Fabric,
            version: "0.16.10".into(),
        }),
    )?;
    let files = install_with_version(
        &sender,
        build.id,
        Source::Modrinth,
        ContentKind::Mod,
        "YL57xq9U",
        Some("Ca054sTe"),
    )?;
    assert_eq!(files.len(), 2);
    let game = sender.game_dir(build.id)?;
    let mods = game.join("mods");
    // Simulate an old filename-only receipt for Iris and a browser download of Sodium renamed by the player.
    let iris = files.iter().find(|name| name.starts_with("iris-")).unwrap();
    let sodium = files
        .iter()
        .find(|name| name.starts_with("sodium-"))
        .unwrap();
    fs::write(
        game.parent().unwrap().join("content.json"),
        serde_json::to_vec(&json!({"Modrinth:mod:YL57xq9U":iris}))?,
    )?;
    fs::rename(mods.join(sodium), mods.join("downloaded.jar"))?;
    let manual = mods.join("custom.jar");
    fs::write(&manual, b"test file; never executed")?;
    trust_mod(
        &sender,
        build.id,
        "custom.jar",
        &fingerprint(&manual, io::sink(), MAX_FILE)?.1,
    )?;
    fs::write(mods.join("ignored.jar.disabled"), b"off")?;
    let link = export(&sender, build.id)?;
    let mut pack = preview(&link)?;
    assert_eq!(pack.files.len(), 3);
    assert_eq!(pack.files.iter().filter(|f| f.pin.is_some()).count(), 2);
    let mut forged = preview(&link)?;
    forged
        .files
        .iter_mut()
        .find(|f| f.pin.is_some())
        .unwrap()
        .sha512 = "0".repeat(128);
    assert!(import(&receiver, &forged.link()?, std::slice::from_ref(&manual)).is_err());
    pack.files
        .retain(|f| f.pin.as_ref().is_none_or(|pin| pin.project != "AANobbMI"));
    assert!(import(&receiver, &pack.link()?, std::slice::from_ref(&manual)).is_err());
    assert!(receiver.state()?.instances.is_empty());
    assert!(!receiver.root().join("cache/content").exists());
    let received = import(&receiver, &link, &[manual])?;
    let game = receiver.game_dir(received.id)?;
    let received_mods = game.join("mods");
    assert_eq!(fs::read_dir(&received_mods)?.count(), 3);
    assert_eq!(
        fs::read(mods.join(iris))?,
        fs::read(received_mods.join(iris))?
    );
    assert_eq!(
        fs::read(mods.join("downloaded.jar"))?,
        fs::read(received_mods.join(sodium))?
    );
    assert!(check_before_launch(&receiver, received.id, game.parent().unwrap()).is_err());
    crate::mods::set_enabled(&receiver, received.id, "custom.jar", false)?;
    check_before_launch(&receiver, received.id, game.parent().unwrap())?;
    Ok(())
}
