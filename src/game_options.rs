mod format;
mod keys;
#[cfg(test)]
mod tests;

use self::format::Format;
use crate::library::Library;
use crate::storage::{lock_file, replace_file};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

type Values = BTreeMap<String, String>;

#[derive(Default, Deserialize, Serialize)]
struct SharedOptions {
    #[serde(default)]
    snapshot: Option<Snapshot>,
    // Older libraries contain just the version-independent bindings and sliders.
    #[serde(flatten)]
    values: Values,
}

#[derive(PartialEq, Deserialize, Serialize)]
struct Snapshot {
    version_id: String,
    // An older client may first drop unknown settings several launches after switching versions.
    #[serde(default)]
    newest_release: String,
    file: FileText,
    // Across client formats, keep opaque options even if an older client drops them on save.
    portable: FileText,
}

// Keep normal options.txt readable in JSON, without losing bytes in older encodings.
#[derive(PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
enum FileText {
    Utf8(String),
    Bytes(Vec<u8>),
}

impl From<Vec<u8>> for FileText {
    fn from(bytes: Vec<u8>) -> Self {
        match String::from_utf8(bytes) {
            Ok(text) => Self::Utf8(text),
            Err(error) => Self::Bytes(error.into_bytes()),
        }
    }
}

impl AsRef<[u8]> for FileText {
    fn as_ref(&self) -> &[u8] {
        match self {
            Self::Utf8(text) => text.as_bytes(),
            Self::Bytes(bytes) => bytes,
        }
    }
}

fn read_optional(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(data) => Ok(Some(data)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("Не удалось прочитать {}", path.display())),
    }
}

fn shared_options(library: &Library) -> Result<SharedOptions> {
    match read_optional(&library.root().join("game-options.json"))? {
        Some(data) => serde_json::from_slice(&data)
            .context("Не удалось прочитать game-options.json; исходный файл сохранён"),
        None => Ok(SharedOptions::default()),
    }
}

fn lines(file: &[u8]) -> impl Iterator<Item = &[u8]> {
    file.split_inclusive(|b| *b == b'\n')
}

fn body(line: &[u8]) -> &[u8] {
    let line = line.strip_suffix(b"\n").unwrap_or(line);
    line.strip_suffix(b"\r").unwrap_or(line)
}

fn name(line: &[u8]) -> &[u8] {
    body(line).split(|b| *b == b':').next().unwrap_or_default()
}

fn pack_selection(line: &[u8]) -> bool {
    // Early Minecraft stored the active texture pack under "skin".
    matches!(
        name(line),
        b"resourcePacks" | b"incompatibleResourcePacks" | b"skin" | b"texturePack"
    )
}

fn entry(line: &[u8]) -> Option<(&str, &str)> {
    str::from_utf8(body(line)).ok()?.split_once(':')
}

fn version_specific(format: &Format, line: &[u8]) -> bool {
    name(line) == b"version"
        || entry(line).is_some_and(|(name, raw)| {
            format
                .fields
                .get(name)
                .is_some_and(|field| format.decode(field, raw).is_some())
        })
}

fn append_line(file: &mut Vec<u8>, line: &[u8]) {
    if !file.is_empty() && !file.ends_with(b"\n") {
        file.push(b'\n');
    }
    file.extend_from_slice(line);
}

/// Apply the launch preference after options sync, including when sync is disabled.
pub(crate) fn set_fullscreen(game: &Path, enabled: bool) -> Result<()> {
    let path = game.join("options.txt");
    let local = read_optional(&path)?.unwrap_or_default();
    let value: &[u8] = if enabled {
        b"fullscreen:true"
    } else {
        b"fullscreen:false"
    };
    let mut updated = Vec::new();
    let mut found = false;
    for line in lines(&local) {
        if line.starts_with(b"fullscreen:") {
            updated.extend_from_slice(value);
            updated.extend_from_slice(&line[body(line).len()..]);
            found = true;
        } else {
            updated.extend_from_slice(line);
        }
    }
    if enabled && !found {
        append_line(&mut updated, value);
        updated.push(b'\n');
    }
    if updated != local {
        replace_file(&path, |f| Ok(f.write_all(&updated)?))?;
    }
    Ok(())
}

impl Snapshot {
    fn for_game(&self, format: &Format, same_version: bool, local: &[u8]) -> Vec<u8> {
        let source = if same_version {
            &self.file
        } else {
            &self.portable
        };
        let mut file = lines(source.as_ref())
            .filter(|l| !pack_selection(l))
            .flatten()
            .copied()
            .collect();
        let source_keys: BTreeSet<_> = lines(source.as_ref()).map(name).collect();
        for line in lines(local) {
            if pack_selection(line)
                || (!same_version
                    && !source_keys.contains(name(line))
                    && version_specific(format, line))
            {
                append_line(&mut file, line);
            }
        }
        file
    }
}

fn values(format: &Format, file: &[u8]) -> Values {
    lines(file)
        .filter_map(|line| {
            let (name, raw) = entry(line)?;
            let field = format.fields.get(name)?;
            Some((field.clone(), format.decode(field, raw)?))
        })
        .collect()
}

fn apply(format: &Format, file: &[u8], shared: &Values, same_version: bool) -> Vec<u8> {
    let mut pending: Values = format
        .fields
        .iter()
        .filter_map(|(name, field)| Some((name.clone(), format.encode(field, shared.get(field)?)?)))
        .collect();
    if pending.is_empty() {
        return file.to_vec();
    }

    let mut result = Vec::with_capacity(file.len());
    let mut seen = BTreeSet::new();
    for line in lines(file) {
        if let Some((name, raw)) = entry(line) {
            seen.insert(name);
            if let Some(new) = pending.get(name) {
                let field = &format.fields[name];
                let old = format.decode(field, raw);
                // Unrecognized values can be modded bindings with extra modifiers.
                if old.is_some() && old != format.decode(field, new) {
                    result.extend_from_slice(name.as_bytes());
                    result.push(b':');
                    result.extend_from_slice(new.as_bytes());
                    result.extend_from_slice(&line[name.len() + 1 + raw.len()..]);
                    continue;
                }
            }
        }
        result.extend_from_slice(line);
    }
    if same_version {
        return result;
    }
    // A modern client runs its options data fixer when the data version is missing.
    // Seed its own version, otherwise fresh key.keyboard.* bindings can be reset.
    if let Some(version) = format.version {
        pending.insert("version".into(), version.to_string());
    }
    let newline = if file.windows(2).any(|s| s == b"\r\n") {
        &b"\r\n"[..]
    } else {
        &b"\n"[..]
    };
    for (name, value) in pending
        .into_iter()
        .filter(|(name, _)| !seen.contains(name.as_str()))
    {
        if !result.is_empty() && !result.ends_with(b"\n") {
            result.extend_from_slice(newline);
        }
        result.extend_from_slice(name.as_bytes());
        result.push(b':');
        result.extend_from_slice(value.as_bytes());
        result.extend_from_slice(newline);
    }
    result
}

pub(crate) struct GameOptions {
    path: PathBuf,
    format: Format,
    before: Values,
    before_file: Vec<u8>,
    version_id: String,
    release_time: String,
    had_snapshot: bool,
}

impl GameOptions {
    /// Called with the instance lock held, immediately before spawning Java.
    pub(crate) fn prepare(
        library: &Library,
        game: &Path,
        client: &Path,
        version_id: &str,
        release_time: &str,
    ) -> Result<Option<Self>> {
        if !library.state()?.settings.sync_game_options {
            return Ok(None);
        }
        let format = Format::from_client(client)
            .context("Не удалось определить формат настроек Minecraft")?;
        let lock = lock_file(&library.root().join("library.lock"))?;
        lock.lock()?;
        if !library.state()?.settings.sync_game_options {
            return Ok(None);
        }
        let path = game.join("options.txt");
        let local = read_optional(&path)?.unwrap_or_default();
        let shared = shared_options(library)?;
        let same_version = shared
            .snapshot
            .as_ref()
            .is_some_and(|s| s.version_id == version_id);
        let base = shared
            .snapshot
            .as_ref()
            .map(|s| s.for_game(&format, same_version, &local));
        let updated = apply(
            &format,
            base.as_deref().unwrap_or(&local),
            &shared.values,
            same_version,
        );
        if updated != local {
            replace_file(&path, |f| Ok(f.write_all(&updated)?))?;
        }
        let mut before = values(&format, &updated);
        // A fresh client uses its defaults until options.txt is written. Compare
        // against those too, so overlapping first launches merge actual edits.
        for (option, field) in &format.fields {
            if !before.contains_key(field) {
                let default = match field.as_str() {
                    "fov" => Some("0".into()),
                    name if name.starts_with("sound.") => Some("1".into()),
                    _ => keys::default_binding(option, field, release_time),
                };
                if let Some(default) = default {
                    before.insert(field.clone(), default);
                }
            }
        }
        Ok(Some(Self {
            path,
            format,
            before,
            before_file: updated,
            version_id: version_id.to_owned(),
            release_time: release_time.to_owned(),
            had_snapshot: base.is_some(),
        }))
    }

    fn snapshot(&self, saved: &[u8], latest: Option<&Snapshot>) -> Snapshot {
        let newest_release = latest.map_or(self.release_time.as_str(), |s| {
            s.newest_release.as_str().max(&self.release_time)
        });
        let before: BTreeMap<_, _> = lines(&self.before_file)
            .map(|l| (name(l), body(l)))
            .collect();
        let previous = latest.map_or(&[][..], |s| s.portable.as_ref());
        let current: BTreeMap<_, _> = lines(previous).map(|l| (name(l), l)).collect();
        let mut file = Vec::new();
        let mut portable = Vec::new();
        let mut seen = BTreeSet::new();
        for mut line in lines(saved).filter(|l| !pack_selection(l)) {
            let key = name(line);
            seen.insert(key);
            if !version_specific(&self.format, line) {
                // An unchanged option must not undo an edit from another running game.
                if before.get(key) == Some(&body(line)) {
                    match current.get(key) {
                        Some(newer) if body(newer) != body(line) => line = newer,
                        None if self.had_snapshot => continue,
                        _ => (),
                    }
                }
                append_line(&mut portable, line);
            }
            append_line(&mut file, line);
        }
        if let Some(latest) = latest {
            let last_keys: BTreeSet<_> = lines(latest.file.as_ref()).map(name).collect();
            for line in lines(previous).filter(|l| !seen.contains(name(l))) {
                let key = name(line);
                if latest.version_id == self.version_id && last_keys.contains(key) {
                    if before.get(key) != Some(&body(line)) {
                        append_line(&mut file, line); // Another session added or edited this option.
                    } else if self.release_time == newest_release {
                        continue; // This client removed the option from the full file.
                    }
                }
                append_line(&mut portable, line);
            }
        }
        Snapshot {
            version_id: self.version_id.clone(),
            newest_release: newest_release.to_owned(),
            file: file.into(),
            portable: portable.into(),
        }
    }

    pub(crate) fn finish(self, library: &Library) -> Result<()> {
        let lock = lock_file(&library.root().join("library.lock"))?;
        lock.lock()?;
        if !library.state()?.settings.sync_game_options {
            return Ok(());
        }
        let Some(file) = read_optional(&self.path)? else {
            return Ok(());
        };
        let mut shared = shared_options(library)?;
        let snapshot = self.snapshot(&file, shared.snapshot.as_ref());
        let mut changed = shared.snapshot.as_ref() != Some(&snapshot);
        shared.snapshot = Some(snapshot);
        for (field, value) in values(&self.format, &file) {
            // An unchanged slider in a second running game must not undo an edit
            // from the first. Newly observed fields only seed missing shared values.
            let current = shared.values.get(&field);
            if current.is_none()
                || (current != Some(&value)
                    && self
                        .before
                        .get(&field)
                        .is_some_and(|old| changed_in_game(&field, old, &value)))
            {
                shared.values.insert(field, value);
                changed = true;
            }
        }
        if changed {
            replace_file(&library.root().join("game-options.json"), |f| {
                Ok(serde_json::to_writer_pretty(f, &shared)?)
            })?;
        }
        Ok(())
    }
}

fn changed_in_game(field: &str, before: &str, after: &str) -> bool {
    // Older clients round sliders to a Java float on save. Keep the original
    // double precision value when the player didn't actually move the slider.
    before != after
        && (field.starts_with("key.") || before.parse::<f32>().ok() != after.parse::<f32>().ok())
}
