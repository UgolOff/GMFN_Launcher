use super::*;
use std::fs::File;
use tempfile::tempdir;
use zip::{ZipWriter, write::SimpleFileOptions};

const MODERN: &str = "2024-12-03";
const ALPHA: &str = "2010-12-02";

#[test]
fn launch_mode_overrides_previous_fullscreen_without_changing_other_options() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("options.txt");
    set_fullscreen(dir.path(), false)?;
    assert!(!path.exists());
    fs::write(
        &path,
        b"fullscreenResolution:1920x1080\r\nmod:\xff\r\nfullscreen:true",
    )?;
    set_fullscreen(dir.path(), false)?;
    assert_eq!(
        fs::read(&path)?,
        b"fullscreenResolution:1920x1080\r\nmod:\xff\r\nfullscreen:false"
    );
    fs::write(&path, b"fov:0.5")?;
    set_fullscreen(dir.path(), true)?;
    assert_eq!(fs::read(&path)?, b"fov:0.5\nfullscreen:true\n");
    Ok(())
}

fn client(path: &Path, entries: &[(&str, &[u8])]) -> Result<()> {
    let mut jar = ZipWriter::new(File::create(path)?);
    for &(name, bytes) in entries {
        jar.start_file(name, SimpleFileOptions::default())?;
        jar.write_all(bytes)?;
    }
    jar.finish()?;
    Ok(())
}

fn modern(root: &Path) -> Result<PathBuf> {
    let path = root.join("modern.jar");
    client(
        &path,
        &[
            ("version.json", br#"{"world_version":4189}"#),
            (
                "assets/minecraft/lang/en_us.json",
                br#"{
        "key.keyboard.unknown":"", "key.jump":"", "key.attack":"", "options.fov":"",
        "soundCategory.master":"", "soundCategory.music":"", "soundCategory.voice":""
    }"#,
            ),
        ],
    )?;
    Ok(path)
}

fn legacy(root: &Path, options: &[&str], labels: &[u8]) -> Result<PathBuf> {
    let mut class = b"\xCA\xFE\xBA\xBE\x00\x00\x00\x31".to_vec();
    class.extend_from_slice(&((options.len() + 3) as u16).to_be_bytes());
    for &text in ["options.txt", "key_"].iter().chain(options) {
        class.push(1);
        class.extend_from_slice(&(text.len() as u16).to_be_bytes());
        class.extend_from_slice(text.as_bytes());
    }
    let path = root.join("legacy.jar");
    client(
        &path,
        &[("settings.class", &class), ("lang/en_US.lang", labels)],
    )?;
    Ok(path)
}

#[test]
fn new_and_existing_instances_share_the_options_file_except_pack_selection() -> Result<()> {
    let dir = tempdir()?;
    let lib = Library::open(dir.path())?;
    let client = modern(dir.path())?;
    let a = dir.path().join("a");
    let b = dir.path().join("b");
    fs::create_dir(&a)?;
    fs::create_dir(&b)?;
    let a_file = a.join("options.txt");
    let b_file = b.join("options.txt");
    let run = GameOptions::prepare(&lib, &a, &client, "1.21.4", MODERN)?.unwrap();
    assert!(!a_file.exists());
    fs::write(
        &a_file,
        b"version:4189\r\nfov:0.5\r\nkey_key.jump:key.keyboard.r\r\nsoundCategory_music:0.25\r\nsoundCategory_voice:0.75\r\nrenderDistance:12\r\nresourcePacks:[\"file/a.zip\"]\r\nincompatibleResourcePacks:[\"file/a.zip\"]\r\nmod.option:\xe9:a\r\n# opaque line\r\n",
    )?;
    run.finish(&lib)?;

    GameOptions::prepare(&Library::open(dir.path())?, &b, &client, "1.21.4", MODERN)?
        .unwrap()
        .finish(&lib)?;
    let fresh = fs::read(&b_file)?;
    assert_eq!(fresh, b"version:4189\r\nfov:0.5\r\nkey_key.jump:key.keyboard.r\r\nsoundCategory_music:0.25\r\nsoundCategory_voice:0.75\r\nrenderDistance:12\r\nmod.option:\xe9:a\r\n# opaque line\r\n");

    let packs = b"resourcePacks:[\"file/b.zip\"]\r\nincompatibleResourcePacks:[]";
    let local = [b"renderDistance:5\r\nother:old\r\n".as_slice(), packs].concat();
    fs::write(&b_file, local)?;
    let run = GameOptions::prepare(&lib, &b, &client, "1.21.4", MODERN)?.unwrap();
    assert_eq!(fs::read(&b_file)?, [fresh.as_slice(), packs].concat());
    lib.update_settings(|s| s.sync_game_options = false)?;
    fs::write(&b_file, b"fov:-0.5\nkey_key.jump:key.keyboard.p\n")?;
    run.finish(&lib)?;
    assert!(GameOptions::prepare(&lib, &b, &client, "1.21.4", MODERN)?.is_none());
    assert_eq!(
        fs::read(&b_file)?,
        b"fov:-0.5\nkey_key.jump:key.keyboard.p\n"
    );
    assert_eq!(shared_options(&lib)?.values["fov"], "0.5");
    Ok(())
}

#[test]
fn legacy_aliases_codes_and_switches_do_not_erase_modern_values() -> Result<()> {
    let dir = tempdir()?;
    let lib = Library::open(dir.path())?;
    let new = modern(dir.path())?;
    let old = legacy(dir.path(), &["sound", "music", "Jump"], b"")?;
    let a = dir.path().join("a");
    let b = dir.path().join("b");
    fs::create_dir(&a)?;
    fs::create_dir(&b)?;
    let options = a.join("options.txt");
    fs::write(
        &options,
        "fov:0.25\nkey_key.jump:key.keyboard.r\nsoundCategory_master:0.35\nsoundCategory_music:0\nsoundCategory_voice:0.8\nfullscreen:true\nmodernOnly:keep\nresourcePacks:[\"file/modern.zip\"]\n",
    )?;
    GameOptions::prepare(&lib, &a, &new, "1.21.4", MODERN)?
        .unwrap()
        .finish(&lib)?;
    fs::write(b.join("options.txt"), "skin:Classic pack.zip\n")?;
    let run = GameOptions::prepare(&lib, &b, &old, "a1.2.6", ALPHA)?.unwrap();
    assert_eq!(
        fs::read_to_string(b.join("options.txt"))?,
        "fullscreen:true\nmodernOnly:keep\nskin:Classic pack.zip\nkey_Jump:19\nmusic:false\nsound:true\n"
    );
    // The first Alpha session can exit without rewriting its file; a later save drops unknown keys.
    run.finish(&lib)?;
    let run = GameOptions::prepare(&lib, &b, &old, "a1.2.6", ALPHA)?.unwrap();
    fs::write(
        b.join("options.txt"),
        "key_Jump:45\nmusic:true\nsound:true\nfullscreen:false\nskin:Classic pack.zip\n",
    )?;
    run.finish(&lib)?;
    let saved = shared_options(&lib)?.values;
    assert_eq!(saved["sound.master"], "0.35");
    assert_eq!(saved["sound.music"], "1");
    assert_eq!(saved["sound.voice"], "0.8");
    assert_eq!(saved["fov"], "0.25");
    GameOptions::prepare(&lib, &b, &old, "a1.2.6", ALPHA)?
        .unwrap()
        .finish(&lib)?;
    GameOptions::prepare(&lib, &a, &new, "1.21.4", MODERN)?;
    let modern = fs::read_to_string(options)?;
    for line in [
        "key_key.jump:key.keyboard.x",
        "fullscreen:false",
        "modernOnly:keep",
        "resourcePacks:[\"file/modern.zip\"]",
    ] {
        assert!(modern.lines().any(|l| l == line), "{modern}");
    }
    assert!(!modern.contains("Classic pack"));
    Ok(())
}

#[test]
fn overlapping_games_merge_edits_and_corrupt_shared_file_is_preserved() -> Result<()> {
    let dir = tempdir()?;
    let lib = Library::open(dir.path())?;
    let jar = modern(dir.path())?;
    let a = dir.path().join("a");
    let b = dir.path().join("b");
    for game in [&a, &b] {
        fs::create_dir(game)?;
    }
    let a_run = GameOptions::prepare(&lib, &a, &jar, "1.21.4", MODERN)?.unwrap();
    let b_run = GameOptions::prepare(&lib, &b, &jar, "1.21.4", MODERN)?.unwrap();
    let a_saved = "fov:0.5\nsoundCategory_music:1.0\nkey_key.jump:key.keyboard.space\nkey_key.attack:key.keyboard.z\n";
    fs::write(a.join("options.txt"), a_saved)?;
    fs::write(
        b.join("options.txt"),
        "fov:0.0\nsoundCategory_music:0.25\nkey_key.jump:key.keyboard.r\nkey_key.attack:key.mouse.left\n",
    )?;
    a_run.finish(&lib)?;
    b_run.finish(&lib)?;
    let saved = shared_options(&lib)?.values;
    assert_eq!(saved["fov"], "0.5");
    assert_eq!(saved["sound.music"], "0.25");
    assert_eq!(saved["key.jump"], "key.keyboard.r");
    assert_eq!(saved["key.attack"], "key.keyboard.z");

    let shared_path = dir.path().join("game-options.json");
    fs::write(&shared_path, "broken json")?;
    assert!(GameOptions::prepare(&lib, &a, &jar, "1.21.4", MODERN).is_err());
    assert_eq!(fs::read_to_string(&shared_path)?, "broken json");
    assert_eq!(fs::read_to_string(a.join("options.txt"))?, a_saved);
    Ok(())
}

#[test]
fn parallel_saves_keep_unrelated_edits_deletions_and_modded_key_modifiers() -> Result<()> {
    let dir = tempdir()?;
    let lib = Library::open(dir.path())?;
    let jar = modern(dir.path())?;
    let a = dir.path().join("a");
    let b = dir.path().join("b");
    fs::create_dir(&a)?;
    fs::create_dir(&b)?;
    let prepare = |game: &Path| GameOptions::prepare(&lib, game, &jar, "1.21.4", MODERN);
    let options = a.join("options.txt");
    fs::write(
        &options,
        "gamma:0\nlang:de_de\nremoved:yes\nfov:0.5\nkey_key.jump:key.keyboard.r\n",
    )?;
    prepare(&a)?.unwrap().finish(&lib)?;
    let first = prepare(&a)?.unwrap();
    let second = prepare(&b)?.unwrap();
    fs::write(
        &options,
        "gamma:1\nlang:de_de\nfov:0.5\nkey_key.jump:key.keyboard.r\n",
    )?;
    first.finish(&lib)?;
    fs::write(
        b.join("options.txt"),
        "gamma:0\nlang:ru_ru\nremoved:yes\nkey_key.jump:key.keyboard.r:ALT\n",
    )?;
    second.finish(&lib)?;
    prepare(&a)?;
    assert_eq!(
        fs::read_to_string(options)?,
        "gamma:1\nlang:ru_ru\nkey_key.jump:key.keyboard.r:ALT\n"
    );
    fs::write(b.join("options.txt"), "key_key.jump:key.keyboard.space\n")?;
    GameOptions::prepare(&lib, &b, &jar, "1.21.5", "2025-03-25")?;
    let other_version = fs::read_to_string(b.join("options.txt"))?;
    assert_eq!(
        other_version
            .lines()
            .filter(|l| l.starts_with("key_key.jump:"))
            .collect::<Vec<_>>(),
        ["key_key.jump:key.keyboard.r:ALT"]
    );
    Ok(())
}

#[test]
fn keys_round_trip_across_input_formats_without_unbinding_unknown_keys() {
    use keys::Keys::*;
    for (code, name) in [
        ("-100", "key.mouse.left"),
        ("-97", "key.mouse.4"),
        ("0", "key.keyboard.unknown"),
        ("17", "key.keyboard.w"),
        ("157", "key.keyboard.right.control"),
    ] {
        assert_eq!(Numeric.decode(code).as_deref(), Some(name));
        assert_eq!(Numeric.encode(name).as_deref(), Some(code));
        assert_eq!(
            ShortNames
                .decode(&ShortNames.encode(name).unwrap())
                .as_deref(),
            Some(name)
        );
    }
    assert_eq!(Numeric.decode("250"), Numeric.encode("250"));
    assert_eq!(Names.encode("250"), None);
    assert_eq!(Numeric.encode("scancode.345"), None);
    assert_eq!(KeyboardOnly.encode("key.mouse.left"), None);
    assert_eq!(KeyboardOnly.encode("key.keyboard.w").as_deref(), Some("17"));
    assert_eq!(ShortNames.encode("key.keyboard.x\nfov:0"), None);
}

#[test]
fn a_new_legacy_client_preserves_an_unusable_binding_until_the_player_rebinds_it() -> Result<()> {
    let dir = tempdir()?;
    let lib = Library::open(dir.path())?;
    let jar = legacy(dir.path(), &["key.forward", "key.inventory"], b"")?;
    let shared = dir.path().join("game-options.json");
    fs::write(&shared, br#"{"key.inventory":"scancode.345"}"#)?;
    for (release_time, saved) in [
        ("2011-02-21", "scancode.345"),
        ("2011-03-30", "key.keyboard.i"),
    ] {
        let game = dir.path().join(release_time);
        fs::create_dir(&game)?;
        let run = GameOptions::prepare(&lib, &game, &jar, release_time, release_time)?.unwrap();
        // I is the factory setting in Beta 1.3 and an explicit edit in Beta 1.4.
        fs::write(game.join("options.txt"), "key_key.inventory:23\n")?;
        run.finish(&lib)?;
        assert_eq!(shared_options(&lib)?.values["key.inventory"], saved);
    }
    let classic = legacy(dir.path(), &["Build"], b"")?;
    let format = Format::from_client(&classic)?;
    assert_eq!(
        apply(&format, b"", &shared_options(&lib)?.values, false),
        b"key_Build:23\n"
    );
    Ok(())
}

#[test]
fn an_old_float_slider_does_not_round_the_shared_double_on_exit() -> Result<()> {
    let dir = tempdir()?;
    let lib = Library::open(dir.path())?;
    let new = modern(dir.path())?;
    let old = legacy(dir.path(), &["music", "parseFloat"], b"")?;
    let a = dir.path().join("a");
    let b = dir.path().join("b");
    fs::create_dir(&a)?;
    fs::create_dir(&b)?;
    fs::write(
        a.join("options.txt"),
        "soundCategory_music:0.4178082191780822\n",
    )?;
    GameOptions::prepare(&lib, &a, &new, "1.21.4", MODERN)?
        .unwrap()
        .finish(&lib)?;
    let run = GameOptions::prepare(&lib, &b, &old, "a1.2.6", ALPHA)?.unwrap();
    fs::write(b.join("options.txt"), "music:0.4178082\n")?;
    run.finish(&lib)?;
    assert_eq!(
        shared_options(&lib)?.values["sound.music"],
        "0.4178082191780822"
    );
    Ok(())
}

#[test]
fn fresh_legacy_files_use_the_clients_own_key_format_and_data_version() -> Result<()> {
    let dir = tempdir()?;
    let shared = Values::from([
        ("key.jump".into(), "key.keyboard.r".into()),
        ("key.inventory".into(), "key.keyboard.r".into()),
    ]);
    // Both 1.12.2 and 17w43a translate mouse buttons, but only the snapshot
    // accepts named keyboard keys. Neither client has version.json.
    for (marker, labels, expected) in [
        ("version:1343", "key.mouse.left=Left\n", "19"),
        (
            "version:1444",
            "key.mouse.left=Left\nkey.unknown=Unknown\n",
            "key.r",
        ),
    ] {
        let jar = legacy(
            dir.path(),
            &[
                "key.attack",
                "key.forward",
                "key.jump",
                "key.inventory",
                "Inventory",
                marker,
            ],
            labels.as_bytes(),
        )?;
        let format = Format::from_client(&jar)?;
        assert_eq!(
            apply(&format, b"", &shared, false),
            format!("key_key.inventory:{expected}\nkey_key.jump:{expected}\n{marker}\n").as_bytes()
        );
    }
    Ok(())
}
