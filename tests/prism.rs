use anyhow::Result;
use gmfn_launcher::content::prism;
use gmfn_launcher::library::Library;
use gmfn_launcher::loaders::LoaderKind;
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use zip::{ZipWriter, write::SimpleFileOptions};

const PACK: &[u8] = br#"{"formatVersion":1,"components":[
    {"uid":"org.lwjgl3","version":"3.3.3","dependencyOnly":true},
    {"uid":"net.minecraft","version":"1.21.4"},
    {"uid":"net.fabricmc.intermediary","version":"1.21.4","dependencyOnly":true},
    {"uid":"net.fabricmc.fabric-loader","version":"0.16.10"}
]}"#;
const CONFIG: &[u8] =
    "[General]\r\nname=\"Мой мир; тест\"\r\nOverrideMemory=true\r\nMaxMemAlloc=4096\r\n".as_bytes();

fn library(root: &Path) -> Result<Library> {
    let lib = Library::open(root.join("gmfn"))?;
    let cache = lib.root().join("cache");
    fs::create_dir(&cache)?;
    fs::write(
        cache.join("catalog.json"),
        br#"{"versions":[{"id":"1.21.4","type":"release","releaseTime":"2024-12-03T10:12:57+00:00",
            "url":"https://piston-meta.mojang.com/version.json","sha1":"0000000000000000000000000000000000000000"}]}"#,
    )?;
    Ok(lib)
}

fn archive(path: &Path, files: &[(&str, &[u8])]) -> Result<()> {
    let mut zip = ZipWriter::new(File::create(path)?);
    for &(name, bytes) in files {
        zip.start_file(name, SimpleFileOptions::default())?;
        zip.write_all(bytes)?;
    }
    zip.finish()?;
    Ok(())
}

#[test]
fn prism_folder_and_export_become_separate_instances() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let lib = library(temp.path())?;
    let source = temp.path().join("prism");
    let original = source.join("minecraft");
    fs::create_dir_all(original.join("saves/World"))?;
    fs::write(source.join("mmc-pack.json"), PACK)?;
    fs::write(source.join("instance.cfg"), CONFIG)?;
    fs::write(original.join("saves/World/level.dat"), b"world")?;
    fs::write(original.join("options.txt"), b"fov:0.5\n")?;
    let folder = prism::import(&lib, &source)?;
    assert_eq!(folder.name, "Мой мир; тест");
    assert_eq!(folder.version_id, "1.21.4");
    assert_eq!(folder.memory_mib.unwrap().get(), 4096);
    let game = lib.game_dir(folder.id)?;
    assert_eq!(fs::read(game.join("options.txt"))?, b"fov:0.5\n");
    fs::write(game.join("saves/World/level.dat"), b"changed copy")?;
    assert_eq!(fs::read(original.join("saves/World/level.dat"))?, b"world");

    let exported = temp.path().join("export.zip");
    archive(
        &exported,
        &[
            ("Prism instance/mmc-pack.json", PACK),
            ("Prism instance/instance.cfg", CONFIG),
            (
                "Prism instance/.minecraft/mods/example.jar.disabled",
                b"mod",
            ),
            ("Prism instance/.minecraft/resourcepacks/pack.zip", b"pack"),
            ("Prism instance/.minecraft/.fabric/cache.jar", b"cache"),
            ("Prism instance/trusted-mods.json", b"[]"),
        ],
    )?;
    let imported = prism::import(&lib, &exported)?;
    assert_ne!(imported.name, folder.name);
    assert_ne!(imported.id, folder.id);
    assert_eq!(lib.state()?.selected_instance, Some(imported.id));
    let loader = imported.loader.unwrap();
    assert_eq!(loader.kind, LoaderKind::Fabric);
    assert_eq!(loader.version, "0.16.10");
    let game = lib.game_dir(imported.id)?;
    assert_eq!(fs::read(game.join("mods/example.jar.disabled"))?, b"mod");
    assert_eq!(fs::read(game.join("resourcepacks/pack.zip"))?, b"pack");
    assert!(!game.join(".fabric").exists());
    assert!(!game.parent().unwrap().join("trusted-mods.json").exists());
    Ok(())
}

#[test]
fn bad_archive_cannot_leave_a_partial_instance() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let lib = library(temp.path())?;
    let exported = temp.path().join("invalid.zip");
    archive(
        &exported,
        &[
            ("mmc-pack.json", PACK),
            ("instance.cfg", CONFIG),
            ("minecraft/options.txt", b"fov:0.5"),
            ("minecraft/../trusted-mods.json", b"[]"),
        ],
    )?;
    let error = prism::import(&lib, &exported).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Некорректный относительный путь")
    );
    assert!(lib.state()?.instances.is_empty());
    assert!(fs::read_dir(lib.root().join("instances"))?.next().is_none());
    Ok(())
}

#[test]
fn prism_import_allows_patches_folder() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let lib = library(temp.path())?;
    let source = temp.path().join("prism-with-patches");
    fs::create_dir_all(source.join("patches"))?;
    fs::create_dir_all(source.join("minecraft"))?;
    fs::write(source.join("mmc-pack.json"), PACK)?;
    fs::write(source.join("instance.cfg"), CONFIG)?;
    fs::write(source.join("patches/net.minecraft.json"), b"{}")?;
    fs::write(source.join("minecraft/options.txt"), b"fov:0.5")?;

    let from_folder = prism::import(&lib, &source)?;
    assert_eq!(from_folder.version_id, "1.21.4");

    let exported = temp.path().join("with-patches.zip");
    archive(
        &exported,
        &[
            ("pack/mmc-pack.json", PACK),
            ("pack/instance.cfg", CONFIG),
            ("pack/patches/net.minecraft.json", b"{}"),
            ("pack/minecraft/options.txt", b"fov:0.5"),
        ],
    )?;
    let from_zip = prism::import(&lib, &exported)?;
    assert_eq!(from_zip.version_id, "1.21.4");
    Ok(())
}

#[test]
fn prism_import_handles_custom_patches_disabled_and_cached_versions() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let lib = library(temp.path())?;
    let pack = br#"{"formatVersion":1,"components":[
        {"uid":"org.lwjgl3","cachedVersion":"3.3.3","dependencyOnly":true},
        {"uid":"net.minecraft","cachedVersion":"1.21.4"},
        {"uid":"org.quiltmc.hashed","version":"1.21.4"},
        {"uid":"net.minecraftforge","version":"47.4.0","disabled":true},
        {"uid":"net.fabricmc.fabric-loader"},
        {"uid":"custom.authlib.patch","cachedName":"Custom Auth"}
    ]}"#;

    let source = temp.path().join("prism-custom-patches");
    fs::create_dir_all(source.join("patches"))?;
    fs::create_dir_all(source.join("minecraft"))?;
    fs::write(source.join("mmc-pack.json"), pack)?;
    fs::write(
        source.join("patches/net.fabricmc.fabric-loader.json"),
        br#"{"uid":"net.fabricmc.fabric-loader","version":"0.16.10"}"#,
    )?;
    fs::write(
        source.join("patches/custom.authlib.patch.json"),
        br#"{"uid":"custom.authlib.patch"}"#,
    )?;
    fs::write(source.join("minecraft/options.txt"), b"fov:0.6")?;

    let from_folder = prism::import(&lib, &source)?;
    assert_eq!(from_folder.version_id, "1.21.4");
    assert_eq!(from_folder.name, "prism-custom-patches");
    let loader = from_folder.loader.unwrap();
    assert_eq!(loader.kind, LoaderKind::Fabric);
    assert_eq!(loader.version, "0.16.10");

    let exported = temp.path().join("custom-patches.zip");
    archive(
        &exported,
        &[
            ("__MACOSX/pack/._mmc-pack.json", b"junk"),
            ("pack\\mmc-pack.json", pack),
            (
                "pack\\patches\\net.fabricmc.fabric-loader.json",
                br#"{"version":"0.16.10"}"#,
            ),
            ("pack\\patches\\custom.authlib.patch.json", b"{}"),
            ("pack\\minecraft\\options.txt", b"fov:0.7"),
        ],
    )?;
    let mut events = Vec::new();
    let from_zip = prism::import_with_progress(&lib, &exported, |e| events.push(e), None)?;
    assert_eq!(from_zip.version_id, "1.21.4");
    assert_eq!(from_zip.loader.unwrap().version, "0.16.10");
    assert!(
        events
            .iter()
            .any(|e| e.stage == "extract" && e.total_files == 1)
    );
    assert!(events.iter().any(|e| e.stage == "finish"));

    let cancel = std::sync::atomic::AtomicBool::new(true);
    let err = prism::import_with_progress(&lib, &exported, |_| {}, Some(&cancel)).unwrap_err();
    assert!(err.to_string().contains("отменён"));
    assert_eq!(lib.state()?.instances.len(), 2);
    Ok(())
}
