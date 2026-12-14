use anyhow::{Context, Result, ensure};
use gmfn_launcher::catalog::Mojang;
use gmfn_launcher::library::Library;
use tempfile::tempdir;

#[test]
#[ignore = "uses Mojang HTTPS and downloads the 1.21.4 client JAR"]
fn official_catalog_manifests_and_client_cache() -> Result<()> {
    let dir = tempdir()?;
    let library = Library::open(dir.path())?;
    let mojang = Mojang::new(library.root())?;
    let fresh = mojang.catalog()?;
    ensure!(fresh.refresh_error.is_none(), "Expected a fresh catalog");
    let local = mojang.cached_catalog()?;
    assert_eq!(fresh.catalog.versions.len(), local.versions.len());
    let snapshot = local
        .versions
        .iter()
        .find(|v| v.kind == "snapshot")
        .context("Missing snapshots")?;
    for version in [
        local.find("1.7.10")?,
        local.find("b1.7.3")?,
        local.find("a1.2.6")?,
        snapshot,
    ] {
        let details = mojang.version_details(version)?;
        assert_eq!(details.id, version.id);
        assert!(details.downloads.client.size > 0);
        if matches!(version.kind.as_str(), "old_alpha" | "old_beta") {
            let jar = mojang.cache_client(&details, |_| {})?;
            assert_eq!(jar.path.metadata()?.len(), details.downloads.client.size);
        }
    }
    let release = local.find("1.21.4")?;
    let instance = library.add_instance(release, Some("Проверка 1.21.4"))?;
    assert!(library.game_dir(instance.id)?.is_dir());
    let details = mojang.version_details(release)?;
    assert_eq!(
        details
            .java_version
            .as_ref()
            .context("Missing Java version")?
            .major_version,
        21
    );
    let mut received = 0;
    let jar = mojang.cache_client(&details, |p| received = p.received_bytes)?;
    assert!(!jar.reused);
    assert_eq!(received, details.downloads.client.size);
    assert_eq!(jar.path.metadata()?.len(), received);
    assert!(mojang.cache_client(&details, |_| {})?.reused);
    println!(
        "{} Mojang versions; {} bytes verified and reused",
        local.versions.len(),
        received
    );
    Ok(())
}
