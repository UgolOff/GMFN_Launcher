use super::*;
use crate::catalog::{CatalogEntry, VersionCatalog};
use crate::loaders::LoaderKind;
use flate2::{Compression, write::ZlibEncoder};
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

fn encode(prefix: &str, bytes: &[u8]) -> Result<String> {
    let mut zip = ZlibEncoder::new(Vec::new(), Compression::default());
    zip.write_all(bytes)?;
    Ok(format!("{prefix}{}", URL_SAFE_NO_PAD.encode(zip.finish()?)))
}

#[test]
fn preview_only_accepts_a_complete_bounded_manifest() -> Result<()> {
    let mut manifest = json!({"name":"Сборка", "minecraft":"1.21.4", "loader":null, "files":[]});
    let legacy = |value: &serde_json::Value| encode(V1_PREFIX, &serde_json::to_vec(value)?);
    let link = legacy(&manifest)?;
    assert_eq!(preview(&link)?.minecraft, "1.21.4");
    assert!(preview(&link.replace("gmfn://pack/", "https://example.org/")).is_err());
    let mut compressed = URL_SAFE_NO_PAD.decode(&link[V1_PREFIX.len()..])?;
    compressed.pop();
    assert!(
        preview(&format!(
            "{V1_PREFIX}{}",
            URL_SAFE_NO_PAD.encode(compressed)
        ))
        .is_err()
    );
    assert!(preview(&encode(V1_PREFIX, &vec![b' '; MAX_JSON + 1])?).is_err());
    let file = json!({"kind":"shader", "name":"pack.zip", "size":1, "sha512":"a".repeat(128)});
    manifest["files"] = json!([file, file]);
    assert!(preview(&legacy(&manifest)?).is_err());
    manifest["files"] = json!([file]);
    manifest["files"][0]["name"] = "../pack.zip".into();
    assert!(preview(&legacy(&manifest)?).is_err());
    manifest["files"][0] = file;
    assert_eq!(preview(&legacy(&manifest)?)?.files.len(), 1);
    manifest["files"][0]["url"] = "https://example.org/file".into();
    assert!(preview(&legacy(&manifest)?).is_err());
    let row = json!(["shader", "pack.zip", 1, "0123456789abcdef"]);
    let commitment = URL_SAFE_NO_PAD.encode([0; 32]);
    let previous = json!({"v":"1.21.4", "h":commitment, "f":[row]});
    let table = json!(["spack.zip", [1], "0123456789abcdef", ""]);
    let short = json!(["1.21.4", null, null, [commitment, table]]);
    let read = |value: &serde_json::Value| preview(&encode(PREFIX, &serde_json::to_vec(value)?)?);
    assert_eq!(
        serde_json::to_value(read(&short)?)?,
        serde_json::to_value(read(&previous)?)?
    );
    for invalid in [
        json!({"v":"1.21.4", "f":[row]}),
        json!({"v":"1.21.4", "h":"bad", "f":[row]}),
        json!({"v":"1.21.4", "h":commitment, "f":[row,row]}),
        json!({"v":"1.21.4", "h":commitment, "f":[["shader","../a.zip",1,["modrinth","p","v"]]]}),
        json!({"v":"1.21.4", "h":commitment, "f":[["shader","a.zip",1,"0"]]}),
        json!({"v":"1.21.4", "url":"https://example.org/file"}),
        json!(["1.21.4", null, null, [null, table]]),
        json!(["1.21.4", null, null, [commitment, table], "extra"]),
    ] {
        assert!(read(&invalid).is_err());
    }
    for columns in [
        json!(["spack.zip|sother.zip", [1], "0123456789abcdef", ""]),
        json!(["s../pack.zip", [1], "0123456789abcdef", ""]),
        json!(["xpack.zip", [1], "project", "mversion"]),
        json!(["spack.zip", [1], "project", "xversion"]),
        json!(["spack.zip", [-1], "project", "mversion"]),
        json!(["spack.zip", [MAX_FILE + 1], "project", "mversion"]),
    ] {
        assert!(read(&json!(["1.21.4", null, null, [commitment, columns]])).is_err());
    }
    manifest["files"] =
        json!([{"kind":"shader", "name":"a.zip", "size":1, "sha512Prefix":"0123456789abcdef"}]);
    manifest["filesHash"] = commitment.into();
    assert!(preview(&legacy(&manifest)?).is_err());
    Ok(())
}

#[test]
fn compact_links_shorten_the_same_pack_and_preserve_its_catalog_pins() -> Result<()> {
    for count in [0, 1, 50] {
        let mut pack = Pack {
            name: "1.21.4".into(),
            minecraft: "1.21.4".into(),
            loader: None,
            files: vec![],
            files_hash: None,
        };
        if count > 0 {
            pack.name = "Для друзей".into();
            pack.loader = Some(Loader {
                kind: LoaderKind::Fabric,
                version: "0.16.10".into(),
            });
        }
        for i in 0..count {
            let sha512 = format!("{:x}", Sha512::digest(format!("addon-{i}")));
            let pin = if i % 2 == 0 {
                Pin {
                    source: Source::Modrinth,
                    project: sha512[..8].into(),
                    version: sha512[8..16].into(),
                }
            } else {
                Pin {
                    source: Source::Curseforge,
                    project: (123450 + i).to_string(),
                    version: (4567890 + i).to_string(),
                }
            };
            pack.files.push(SharedFile {
                kind: ContentKind::Mod,
                name: format!("addon-{i}-fabric-1.21.4.jar"),
                size: 100_000 + i * 123,
                pin: Some(pin),
                hash: FileHash::Full(sha512),
            });
        }
        let legacy = encode(V1_PREFIX, &serde_json::to_vec(&pack)?)?;
        let previous = compact::row_link(preview(&legacy)?)?;
        let link = pack.link(None)?;
        let decoded = preview(&link)?;
        assert_eq!(
            serde_json::to_value(&decoded)?,
            serde_json::to_value(preview(&previous)?)?
        );
        let original = preview(&legacy)?;
        assert_eq!(decoded.name, original.name);
        assert_eq!(
            serde_json::to_value(&decoded.loader)?,
            serde_json::to_value(&original.loader)?
        );
        assert_eq!(decoded.files.len(), count as usize);
        for (new, old) in decoded.files.iter().zip(original.files) {
            assert_eq!(
                (&new.name, new.kind, new.size),
                (&old.name, old.kind, old.size)
            );
            assert_eq!(
                serde_json::to_value(&new.pin)?,
                serde_json::to_value(&old.pin)?
            );
            assert!(serde_json::to_value(new)?.get("sha512").is_none());
        }
        eprintln!(
            "{count} add-ons: {} -> {} characters",
            previous.len(),
            link.len()
        );
        assert!(link.len() < previous.len());
        assert!(previous.len() < legacy.len());
        if count == 50 {
            assert!(link.len() * 3 < legacy.len());
        }
    }
    Ok(())
}

fn id_manifest(link: &str) -> Result<ids::Manifest> {
    let wire = URL_SAFE_NO_PAD.decode(link.strip_prefix(PREFIX).unwrap())?;
    let mut bytes = Vec::new();
    flate2::read::ZlibDecoder::new(&wire[..]).read_to_end(&mut bytes)?;
    assert_eq!(bytes[0], ids::TAG);
    Ok(serde_json::from_slice(&bytes[1..])?)
}

#[test]
fn version_ids_shorten_46_catalog_files_and_resolve_in_manifest_order() -> Result<()> {
    let id = |label: String| -> String {
        const DIGITS: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
        sha2::Sha256::digest(label)[..8]
            .iter()
            .map(|b| DIGITS[usize::from(*b) % 62] as char)
            .collect()
    };
    let mut pack = Pack {
        name: "Моя сборка".into(),
        minecraft: "1.21.4".into(),
        loader: Some(Loader {
            kind: LoaderKind::Fabric,
            version: "0.16.10".into(),
        }),
        files: Vec::new(),
        files_hash: None,
    };
    let mut versions = HashMap::new();
    for i in 0..46 {
        let kind = if i < 42 {
            ContentKind::Mod
        } else {
            ContentKind::Resourcepack
        };
        let ext = if i < 42 { "jar" } else { "zip" };
        let hash = format!("{:x}", Sha512::digest(format!("addon-{i}")));
        let size = 1 + u64::from_str_radix(&hash[..6], 16)?;
        let name = format!(
            "{}-{}.0.{i}-mc1.21.4.{ext}",
            id(format!("filename-{i}")),
            i % 4
        );
        let project = id(format!("project-{i}"));
        let version = id(format!("version-{i}"));
        versions.insert(version.clone(), serde_json::from_value(json!({ "id":version, "project_id":project, "version_type":"release", "game_versions":["1.21.4"], "loaders":["fabric"], "dependencies":[], "files":[{"filename":name,"size":size,"hashes":{"sha512":hash,"sha1":"0".repeat(40)},"primary":true,"url":""}]}))?);
        pack.files.push(SharedFile {
            kind,
            name,
            size,
            hash: FileHash::Full(hash),
            pin: Some(Pin {
                source: Source::Modrinth,
                project,
                version,
            }),
        });
    }
    let previous = pack.clone().link(None)?;
    let link = pack.clone().link(Some(&HashMap::new()))?;
    eprintln!(
        "46 Modrinth files (42 mods, 4 resource packs): {} -> {} characters",
        previous.len(),
        link.len()
    );
    assert!(link.len() * 3 < previous.len());
    let resolved = id_manifest(&link)?.resolve(|mr, cf| {
        assert_eq!(mr.len(), 46);
        assert!(cf.is_empty());
        Ok((versions, HashMap::new()))
    })?;
    assert_eq!(
        serde_json::to_value(resolved.files)?,
        serde_json::to_value(pack.files)?
    );
    assert!(
        id_manifest(&link)?
            .resolve(|_, _| Ok(Default::default()))
            .is_err()
    );
    Ok(())
}

#[test]
fn multiple_artifacts_require_a_unique_selector_and_curseforge_uses_the_file_id() -> Result<()> {
    let a = "ab".repeat(64);
    let b = format!("{}cd", &a[..126]);
    let mr: serde_json::Value = json!({"id":"abc","project_id":"pr","version_type":"release","loaders":["fabric"],"game_versions":["1.21.4"],"dependencies":[],"files":[
        {"filename":"first.jar","hashes":{"sha1":"","sha512":a},"size":10,"primary":true,"url":""},
        {"filename":"second.jar","hashes":{"sha1":"","sha512":b},"size":11,"primary":false,"url":""}]});
    let cf = json!({"id":37,"modId":91,"fileName":"other.zip","fileLength":12,"isAvailable":true,"releaseType":1,"gameVersions":["1.21.4"],"hashes":[],"dependencies":[]});
    let fetch = |_: &[&str], _: &[u64]| {
        Ok((
            HashMap::from([("abc".into(), serde_json::from_value(mr.clone())?)]),
            HashMap::from([(37, serde_json::from_value(cf.clone())?)]),
        ))
    };
    let data = |token: &str| {
        serde_json::from_value::<ids::Manifest>(json!([
            "1.21.4",
            null,
            [4, "0.16.10"],
            URL_SAFE_NO_PAD.encode([0; 32]),
            [["s", "local.zip", 1, "0123456789abcdef"], token, "R37"]
        ]))
    };
    assert!(data("mabc")?.resolve(fetch).is_err());
    assert!(data("mabc~ab")?.resolve(fetch).is_err());
    let exact = data(&format!("mabc~{}", &b[..127]))?.resolve(fetch)?;
    assert!(exact.files[0].pin.is_none());
    assert_eq!(exact.files[1].name, "second.jar");
    assert_eq!(
        ids::file_hint(&exact.files[1], &serde_json::from_value(mr)?),
        Some(&b[..127])
    );
    assert_eq!(exact.files[2].pin.as_ref().unwrap().project, "91");
    for invalid in ["R-1", "M37~00", "mabc~x", "mabc~", "xabc", "R37"] {
        assert!(
            data(invalid)?
                .resolve(|_, _| panic!("invalid reference made a network request"))
                .is_err()
        );
    }
    Ok(())
}

#[test]
fn companion_zip_copies_only_manifest_files_and_rejects_mismatched_bytes_atomically() -> Result<()>
{
    let temp = tempfile::tempdir()?;
    let lib = Library::open(temp.path().join("library"))?;
    let instance = lib.add_instance(&prepare_catalog(&lib)?, None)?;
    let game = lib.game_dir(instance.id)?;
    let mut pack = Pack {
        name: "Друзья".into(),
        minecraft: "1.21.4".into(),
        loader: None,
        files: Vec::new(),
        files_hash: None,
    };
    for (kind, bytes) in [
        (ContentKind::Resourcepack, b"textures".as_slice()),
        (ContentKind::Shader, b"lighting"),
    ] {
        let name = "пак.zip";
        fs::create_dir_all(game.join(kind.folder()))?;
        fs::write(game.join(kind.folder()).join(name), bytes)?;
        pack.files.push(SharedFile {
            kind,
            name: name.into(),
            size: bytes.len() as u64,
            hash: FileHash::Full(format!("{:x}", Sha512::digest(bytes))),
            pin: None,
        });
    }
    let link = pack.clone().link(None)?;
    let archive = temp.path().join("renamed.zip");
    local::write(&archive, game.parent().unwrap(), &pack.files)?;
    let imported = import(&lib, &link, std::slice::from_ref(&archive))?;
    assert_eq!(
        fs::read(lib.game_dir(imported.id)?.join("shaderpacks/пак.zip"))?,
        b"lighting"
    );
    assert_eq!(
        fs::read(lib.game_dir(imported.id)?.join("resourcepacks/пак.zip"))?,
        b"textures"
    );
    let original = fs::read(&archive)?;
    fs::write(game.join("shaderpacks/пак.zip"), b"modified")?;
    assert!(local::write(&archive, game.parent().unwrap(), &pack.files).is_err());
    assert_eq!(fs::read(&archive)?, original);
    pack.files[1].hash = FileHash::Full(format!("{:x}", Sha512::digest(b"modified")));
    local::write(&archive, game.parent().unwrap(), &pack.files)?;
    assert!(import(&lib, &link, &[archive]).is_err());
    assert_eq!(lib.state()?.instances.len(), 2);
    assert_eq!(fs::read_dir(lib.root().join("instances"))?.count(), 2);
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
    let pack = Pack {
        name: original.name.clone(),
        minecraft: entry.id,
        loader: None,
        files: vec![SharedFile {
            kind: ContentKind::Resourcepack,
            name: "pack.zip".into(),
            size: 4,
            hash: FileHash::Full(digest),
            pin: None,
        }],
        files_hash: None,
    };
    let legacy = encode(V1_PREFIX, &serde_json::to_vec(&pack)?)?;
    let previous = compact::row_link(preview(&legacy)?)?;
    let link = pack.link(None)?;
    fs::write(&input, b"fake")?;
    assert!(import(&lib, &link, std::slice::from_ref(&input)).is_err());
    assert_eq!(lib.state()?.selected_instance, Some(original.id));
    assert_eq!(fs::read_dir(temp.path().join("instances"))?.count(), 1);
    fs::write(&input, b"pack")?;
    let mut wrong = preview(&link)?;
    wrong.files_hash = Some(URL_SAFE_NO_PAD.encode([0; 32]));
    assert!(
        import(&lib, &wrong.link(None)?, std::slice::from_ref(&input))
            .unwrap_err()
            .to_string()
            .contains("Контрольная сумма")
    );
    assert_eq!(fs::read_dir(temp.path().join("instances"))?.count(), 1);
    let imported = import(&lib, &link, std::slice::from_ref(&input))?;
    assert_ne!(imported.id, original.id);
    assert_eq!(imported.name, "Друзья (1)");
    assert_eq!(
        fs::read(lib.game_dir(imported.id)?.join("resourcepacks/pack.zip"))?,
        b"pack"
    );
    assert!(!lib.game_dir(original.id)?.join("resourcepacks").exists());
    for link in [previous, legacy] {
        let older = import(&lib, &link, std::slice::from_ref(&input))?;
        assert_eq!(
            fs::read(lib.game_dir(older.id)?.join("resourcepacks/pack.zip"))?,
            b"pack"
        );
    }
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
    assert_eq!(check_before_launch(&lib, build.id, root)?, ["manual.jar"]);
    let hash = format!("{:x}", Sha512::digest(b"one"));
    trust_mod(&lib, build.id, "manual.jar", &hash)?;
    assert!(check_before_launch(&lib, build.id, root)?.is_empty());
    fs::write(&path, b"two")?;
    assert_eq!(check_before_launch(&lib, build.id, root)?, ["manual.jar"]);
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
    assert!(check_before_launch(&lib, build.id, root)?.is_empty());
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
    assert_eq!(files.installed.len(), 2);
    let game = sender.game_dir(build.id)?;
    let mods = game.join("mods");
    // Simulate an old filename-only receipt for Iris and a browser download of Sodium renamed by the player.
    let iris = files
        .installed
        .iter()
        .find(|name| name.starts_with("iris-"))
        .unwrap();
    let sodium = files
        .installed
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
    let archive = temp.path().join("files.zip");
    let link = export_with_archive(&sender, build.id, || Some(archive.clone()))?.link;
    let mut pack = preview(&link)?;
    assert_eq!(pack.files.len(), 3);
    assert_eq!(pack.files.iter().filter(|f| f.pin.is_some()).count(), 2);
    let mut forged = preview(&link)?;
    forged.files_hash = Some(URL_SAFE_NO_PAD.encode([0; 32]));
    assert!(
        import(
            &receiver,
            &forged.link(None)?,
            std::slice::from_ref(&manual)
        )
        .is_err()
    );
    pack.files
        .retain(|f| f.pin.as_ref().is_none_or(|pin| pin.project != "AANobbMI"));
    assert!(import(&receiver, &pack.link(None)?, std::slice::from_ref(&manual)).is_err());
    assert!(receiver.state()?.instances.is_empty());
    assert!(!receiver.root().join("cache/content").exists());
    let received = import(&receiver, &link, &[archive])?;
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
    assert_eq!(
        check_before_launch(&receiver, received.id, game.parent().unwrap())?,
        ["custom.jar"]
    );
    crate::mods::set_enabled(&receiver, received.id, "custom.jar", false)?;
    assert!(check_before_launch(&receiver, received.id, game.parent().unwrap())?.is_empty());
    Ok(())
}
