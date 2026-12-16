use super::*;
use crate::launch::ModFailure;
use regex::Regex;
use std::io::Read;

#[derive(Debug, PartialEq)]
struct Requirement {
    requester: String,
    dependency: String,
    range: String,
}

fn parse(lines: &[String]) -> Vec<Requirement> {
    let fabric = Regex::new(r"(?i)\bmod '([^']+)' \(([\w.-]+)\) \S+ requires (.+?) of (?:mod |library )?'[^']+' \(([\w.-]+)\)").unwrap();
    let forge = Regex::new(r"(?i)\bmod\s+['\x22]?([\w.-]+)['\x22]?\s+(?:requires|depends on)\s+['\x22]?([\w.-]+)['\x22]?\s+(.+?)(?:\s+currently,|$)").unwrap();
    let requested = Regex::new(
        r"(?i)Mod ID: '([\w.-]+)', Requested by: '([\w.-]+)', Expected range: '([^']+)'",
    )
    .unwrap();
    let mut result = Vec::new();
    for line in lines {
        let req = if let Some(c) = fabric.captures(line) {
            Requirement {
                requester: format!("{} ({})", &c[1], &c[2]),
                dependency: c[4].into(),
                range: c[3].into(),
            }
        } else if let Some(c) = requested.captures(line) {
            Requirement {
                requester: c[2].into(),
                dependency: c[1].into(),
                range: c[3].into(),
            }
        } else if let Some(c) = forge.captures(line) {
            Requirement {
                requester: c[1].into(),
                dependency: c[2].into(),
                range: c[3].trim().into(),
            }
        } else {
            continue;
        };
        if !result.contains(&req) {
            result.push(req);
        }
    }
    result
}

fn version(raw: &str) -> Option<semver::Version> {
    let raw = raw.trim().trim_start_matches('v');
    let split = raw.find(['-', '+']).unwrap_or(raw.len());
    let (core, suffix) = raw.split_at(split);
    let padding = match core.matches('.').count() {
        0 => ".0.0",
        1 => ".0",
        _ => "",
    };
    semver::Version::parse(&format!("{core}{padding}{suffix}")).ok()
}

// Loader ranges compare precedence, ignoring build metadata such as +mc1.21.4.
fn accepts(v: &semver::Version, range: &str) -> bool {
    let range = range
        .trim()
        .trim_start_matches("any ")
        .trim_start_matches("version ")
        .trim_start_matches("of ");
    if let Some((lo, hi)) = range.split_once(" or above, and below ") {
        return accepts(v, &format!("[{lo},{hi})"));
    }
    let compare = |s: &str| version(s).map(|bound| v.cmp_precedence(&bound));
    if range.starts_with(['[', '(']) && range.ends_with([']', ')']) {
        let inner = &range[1..range.len() - 1];
        if let Some((lo, hi)) = inner.split_once(',') {
            return (lo.is_empty()
                || compare(lo).is_some_and(|o| o.is_gt() || o.is_eq() && range.starts_with('[')))
                && (hi.is_empty()
                    || compare(hi)
                        .is_some_and(|o| o.is_lt() || o.is_eq() && range.ends_with(']')));
        }
        return range.starts_with('[')
            && range.ends_with(']')
            && compare(inner).is_some_and(|o| o.is_eq());
    }
    if let Some((lo, hi)) = range
        .strip_prefix("between ")
        .and_then(|s| s.split_once(" and "))
    {
        let bound = |s: &str, lower: bool| {
            let Some((n, kind)) = s.split_once(" (") else {
                return false;
            };
            matches!(kind, "inclusive)" | "exclusive)")
                && compare(n).is_some_and(|o| {
                    if o.is_eq() {
                        kind == "inclusive)"
                    } else {
                        o.is_gt() == lower
                    }
                })
        };
        return bound(lo, true) && bound(hi, false);
    }
    if let Some(n) = range
        .strip_suffix(" or later")
        .or_else(|| range.strip_suffix(" or above"))
    {
        return compare(n).is_some_and(|o| o.is_ge());
    }
    if let Some(n) = range
        .strip_suffix(" or earlier")
        .or_else(|| range.strip_suffix(" or below"))
    {
        return compare(n).is_some_and(|o| o.is_le());
    }
    if let Some(n) = range.strip_prefix("before ") {
        return compare(n).is_some_and(|o| o.is_lt());
    }
    if let Some(n) = range.strip_prefix("after ") {
        return compare(n).is_some_and(|o| o.is_gt());
    }
    range.split_whitespace().next().is_some()
        && range.split_whitespace().all(|term| {
            let op = term.trim_end_matches(|c: char| !matches!(c, '<' | '>' | '='));
            compare(&term[op.len()..]).is_some_and(|o| match op {
                "" | "=" => o.is_eq(),
                ">=" => o.is_ge(),
                ">" => o.is_gt(),
                "<=" => o.is_le(),
                "<" => o.is_lt(),
                _ => false,
            })
        })
}

fn mod_ids(path: &Path, loader: LoaderKind) -> Option<Vec<String>> {
    let mut zip = zip::ZipArchive::new(File::open(path).ok()?).ok()?;
    let paths: &[&str] = match loader {
        LoaderKind::Fabric => &["fabric.mod.json"],
        LoaderKind::Quilt => &["quilt.mod.json", "fabric.mod.json"],
        LoaderKind::Forge => &["META-INF/mods.toml"],
        LoaderKind::Neoforge => &["META-INF/neoforge.mods.toml", "META-INF/mods.toml"],
    };
    for &name in paths {
        let Ok(entry) = zip.by_name(name) else {
            continue;
        };
        let mut data = String::new();
        entry.take(524_288).read_to_string(&mut data).ok()?;
        if name.ends_with(".toml") {
            let meta: toml::Value = toml::from_str(&data).ok()?;
            return Some(
                meta.get("mods")?
                    .as_array()?
                    .iter()
                    .filter_map(|m| Some(m.get("modId")?.as_str()?.to_owned()))
                    .collect(),
            );
        }
        let meta: serde_json::Value = serde_json::from_str(&data).ok()?;
        return Some(vec![
            meta.get("quilt_loader")
                .unwrap_or(&meta)
                .get("id")?
                .as_str()?
                .to_owned(),
        ]);
    }
    None
}

fn catalog_version(label: &str, game: &str, dependency: &str) -> Option<semver::Version> {
    let mut label = label.trim().trim_end_matches(".jar");
    // Modrinth also uses labels such as mc1.21.4-0.6.13-fabric.
    for tag in [
        dependency,
        "fabric",
        "quilt",
        "neoforge",
        "forge",
        &format!("mc{game}"),
        game,
    ] {
        if let Some(rest) = label.strip_prefix(tag).and_then(|s| s.strip_prefix('-')) {
            label = rest;
        }
        if let Some(rest) = label.strip_suffix(tag).and_then(|s| s.strip_suffix('-')) {
            label = rest;
        }
    }
    version(label)
}

fn choose(
    current: &Current,
    files: &[Current],
    ranges: &[&str],
    options: Vec<Version>,
    game: &str,
    dependency: &str,
) -> Option<Version> {
    let matches = |label: &str| {
        catalog_version(label, game, dependency)
            .is_some_and(|v| ranges.iter().all(|r| accepts(&v, r)))
    };
    if ranges.is_empty() || matches(&current.label) {
        return None;
    }
    let unchanged = HashMap::new();
    options.into_iter().find(|v| {
        v.stable
            && v.id != current.version
            && matches(&v.label)
            && !current.conflicts_with(v, files, &unchanged)
    })
}

pub fn repair(
    lib: &Library,
    id: Uuid,
    failure: &ModFailure,
    progress: impl Fn(LaunchProgress),
) -> Result<Report> {
    let requirements = parse(&failure.diagnostics);
    let mut report = Report::default();
    let state = lib.state()?;
    let instance = state.instance(id)?;
    let Some(loader) = &instance.loader else {
        return Ok(report);
    };
    if requirements.is_empty() {
        return Ok(report);
    }
    progress(LaunchProgress::new("Ищем совместимые версии модов", 0, 0));
    let folder = content_folder(lib, id, ContentKind::Mod, false)?.context("Нет папки модов")?;
    let active: Vec<_> = list_files(lib, id, ContentKind::Mod)?
        .into_iter()
        .filter(|m| m.enabled)
        .collect();
    let mut owners = HashMap::<String, Vec<&str>>::new();
    for m in &active {
        for key in mod_ids(&folder.join(&m.file_name), loader.kind).unwrap_or_default() {
            owners.entry(key).or_default().push(&m.file_name);
        }
    }
    let mut groups = BTreeMap::<&str, Vec<&Requirement>>::new();
    for r in &requirements {
        report.warnings.push(format!(
            "{} требует {} ({}).",
            r.requester,
            r.dependency,
            r.range.trim_start_matches("version ")
        ));
        if let Some([name]) = owners.get(&r.dependency).map(Vec::as_slice) {
            groups.entry(name).or_default().push(r);
        } else {
            report.warnings.push(format!(
                "Не удалось однозначно определить файл {}.",
                r.dependency
            ));
        }
    }
    if groups.is_empty() {
        return Ok(report);
    }
    let only: Vec<_> = active
        .iter()
        .map(|m| (ContentKind::Mod, m.file_name.as_str()))
        .collect();
    let files = identify(lib, instance, &only, &mut report, progress, false)?;
    let game = lib.game_dir(id)?;
    let index = read_index(game.parent().context("Нет папки сборки")?)?;
    for (name, requirements) in groups {
        let dependency = &requirements[0].dependency;
        if requirements.iter().any(|r| &r.dependency != dependency) {
            report.warnings.push(format!(
                "{name} содержит несколько зависимостей с разными ID."
            ));
            continue;
        }
        let ranges: Vec<_> = requirements.iter().map(|r| r.range.as_str()).collect();
        let Some(current) = files.iter().find(|f| f.file_name == name) else {
            report
                .warnings
                .push(format!("Не удалось определить проект для {name}."));
            continue;
        };
        if mod_update_excluded(
            instance,
            current.base_name(),
            &current.sha512,
            is_held(&index, current),
        ) {
            continue;
        }
        let options = Catalog::new(lib, instance, current.source)
            .and_then(|catalog| compatible_versions(&catalog, current, None));
        let Ok(options) = options else {
            report
                .warnings
                .push(format!("Не удалось получить версии для {name}."));
            continue;
        };
        if let Some(target) = choose(
            current,
            &files,
            &ranges,
            options,
            &instance.version_id,
            dependency,
        ) {
            report.updates.push(Update {
                rollback: older(current, &target),
                current: current.clone(),
                target,
            });
        } else {
            report
                .warnings
                .push(format!("Для {name} подходящей замены не найдено."));
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn loader_messages() {
        let req = parse(&[
            "- Mod 'Iris Shaders' (iris) 1.8.0 requires version 0.6.5 of mod 'Sodium' (sodium), but only the wrong version is present: 0.6.9!".into(),
            "Mod example requires sodium 0.6.0 or above".into(),
            "Mod ID: 'sodium', Requested by: 'other', Expected range: '[0.6,0.7)', Actual version: '0.8'".into(),
            "Currently, sodium is 0.8".into(),
        ]);
        assert_eq!(req.len(), 3);
        assert_eq!(req[0].requester, "Iris Shaders (iris)");
        assert_eq!(req[0].range, "version 0.6.5");
        assert_eq!(req[1].requester, "example");
        assert_eq!(req[2].range, "[0.6,0.7)");
        assert!(req.iter().all(|r| r.dependency == "sodium"));
    }

    #[test]
    fn range_boundaries() {
        let v = version("0.6.10+mc1.21.4").unwrap();
        for r in [
            "version 0.6.10",
            "0.6.9 or later",
            ">=0.6 <0.7",
            "[0.6.10,)",
            "any version between 0.6 (inclusive) and 0.7 (exclusive)",
        ] {
            assert!(accepts(&v, r), "{r}");
        }
        for r in [
            "(,0.6.10)",
            "version 0.6.9",
            "before 0.6.10",
            "unknown",
            ">=0.6 <0.6.10",
        ] {
            assert!(!accepts(&v, r), "{r}");
        }
    }

    #[test]
    fn picks_only_matching_stable_rollback() {
        let mut current = super::super::tests::current("renamed.jar");
        current.label = "0.7.1".into();
        let options = || {
            ["0.7.0", "0.6.15", "0.6.9", "mc1.21.4-0.6.13-fabric"]
                .into_iter()
                .map(|label| Version {
                    id: label.into(),
                    label: label.into(),
                    date: "2024-01-01T00:00:00Z".into(),
                    stable: label != "0.6.15",
                    rules: Rules::default(),
                })
                .collect()
        };
        let target = choose(
            &current,
            &[],
            &["[0.6,0.7)", "version 0.6.10 or later"],
            options(),
            "1.21.4",
            "sodium",
        )
        .unwrap();
        assert_eq!(target.label, "mc1.21.4-0.6.13-fabric");
        assert!(older(&current, &target));
        assert!(
            choose(
                &current,
                &[],
                &["<0.7", ">=0.7"],
                options(),
                "1.21.4",
                "sodium"
            )
            .is_none()
        );
        assert_eq!(
            catalog_version("sodium-fabric-0.6.13.jar", "1.21.4", "sodium"),
            version("0.6.13")
        );
    }

    #[test]
    fn ids_come_from_loader_metadata() -> Result<()> {
        use std::io::Write;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("unrelated.jar");
        let mut jar = zip::ZipWriter::new(File::create(&path)?);
        jar.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())?;
        jar.write_all(br#"{"id":"sodium"}"#)?;
        jar.start_file(
            "META-INF/mods.toml",
            zip::write::SimpleFileOptions::default(),
        )?;
        jar.write_all(b"[[mods]]\nmodId='example'")?;
        jar.finish()?;
        assert_eq!(mod_ids(&path, LoaderKind::Fabric).unwrap(), ["sodium"]);
        assert_eq!(mod_ids(&path, LoaderKind::Forge).unwrap(), ["example"]);
        Ok(())
    }
}
