use super::{
    Catalog, CurseData, CurseProject, InstalledFile, MODRINTH, MrProject, Source, content_key,
    read_index, sharing, updates::mod_update_excluded,
};
use crate::library::Library;
use crate::mods::{self, ContentKind, DISABLED_SUFFIX, ModFile};
use crate::remote::{identifier, json};
use anyhow::{Context, Result, ensure};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, io};
use uuid::Uuid;

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct ProjectCard {
    pub title: String,
    pub description: String,
    pub icon_url: Option<String>,
}

#[derive(Clone, Serialize)]
struct CatalogProject {
    source: Source,
    id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    card: Option<ProjectCard>,
}

#[derive(Serialize)]
pub struct InstalledContent {
    #[serde(flatten)]
    file: ModFile,
    #[serde(rename = "skipUpdates")]
    skip_updates: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<CatalogProject>,
}

pub fn list(lib: &Library, id: Uuid, kind: ContentKind) -> Result<Vec<InstalledContent>> {
    let files = mods::list_files(lib, id, kind)?;
    if files.is_empty() {
        return Ok(Vec::new());
    }
    let game = lib.game_dir(id)?;
    let folder = game.parent().context("Нет папки сборки")?;
    // A missing or unreadable index must not hide files the player can toggle or remove.
    let index = read_index(folder).unwrap_or_default();
    let state = lib.state()?;
    let instance = state.instance(id)?;
    let mut held_files = HashMap::new();
    let mut projects = HashMap::<_, CatalogProject>::new();
    for source in [Source::Modrinth, Source::Curseforge] {
        let prefix = content_key(source, kind, "");
        for (key, file) in &index {
            let Some(id) = key.strip_prefix(&prefix) else {
                continue;
            };
            let card = match file {
                InstalledFile::Legacy(_) => None,
                InstalledFile::Pinned { card, .. } => card.clone(),
            };
            let name = file.name();
            if let InstalledFile::Pinned {
                hold: true, sha512, ..
            } = file
            {
                held_files.insert(name, sha512);
            }
            if projects
                .get(name)
                .is_none_or(|old| old.card.is_none() && card.is_some())
            {
                projects.insert(
                    name,
                    CatalogProject {
                        source,
                        id: id.into(),
                        card,
                    },
                );
            }
        }
    }
    Ok(files
        .into_iter()
        .map(|file| {
            let name = file
                .file_name
                .strip_suffix(DISABLED_SUFFIX)
                .unwrap_or(&file.file_name);
            let project = projects.get(name).cloned();
            let skip_updates = kind == ContentKind::Mod
                && (!instance.mod_update_exclusions.is_empty() || held_files.contains_key(name))
                && sharing::fingerprint(
                    &game.join("mods").join(&file.file_name),
                    io::sink(),
                    sharing::MAX_FILE,
                )
                .is_ok_and(|(_, digest)| {
                    let held = held_files.get(name).is_some_and(|hash| **hash == digest);
                    mod_update_excluded(instance, name, &digest, held)
                });
            InstalledContent {
                file,
                project,
                skip_updates,
            }
        })
        .collect())
}

pub fn projects(
    lib: &Library,
    id: Uuid,
    source: Source,
    ids: &[String],
) -> Result<HashMap<String, ProjectCard>> {
    ensure!((1..=50).contains(&ids.len()), "Недопустимое число проектов");
    let state = lib.state()?;
    let cat = Catalog::new(lib, state.instance(id)?, source)?;
    let mut cards: HashMap<_, _> = match source {
        Source::Modrinth => {
            let ids = ids
                .iter()
                .map(|id| identifier(id))
                .collect::<Result<Vec<_>>>()?;
            let response: Vec<MrProject> = json(
                cat.client
                    .get(format!("{MODRINTH}/projects"))
                    .query(&[("ids", serde_json::to_string(&ids)?)]),
            )?;
            response.into_iter().map(|p| (p.id, p.card)).collect()
        }
        Source::Curseforge => {
            let ids = ids
                .iter()
                .map(|id| Ok(id.parse::<u64>()?))
                .collect::<Result<Vec<_>>>()?;
            let response: CurseData<Vec<CurseProject>> = json(
                cat.curse_request(Method::POST, "mods")?
                    .json(&serde_json::json!({ "modIds": ids })),
            )?;
            response
                .data
                .into_iter()
                .filter(|p| p.game_id == 432)
                .map(|p| (p.id.to_string(), p.into_card()))
                .collect()
        }
    };
    cards.retain(|id, _| ids.contains(id));
    Ok(cards)
}
