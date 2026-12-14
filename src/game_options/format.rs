use super::keys::Keys;
use anyhow::{Context, Result};
use serde::de::IgnoredAny;
use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use zip::ZipArchive;

pub(super) struct Format {
    // Local options.txt name -> version-independent name in the shared file.
    pub fields: BTreeMap<String, String>,
    pub version: Option<u32>,
    keys: Keys,
    sound_switches: bool,
}

const EARLY_ACTIONS: &[(&str, &str)] = &[
    ("Forward", "forward"),
    ("Back", "back"),
    ("Left", "left"),
    ("Right", "right"),
    ("Jump", "jump"),
    ("Sneak", "sneak"),
    ("Drop", "drop"),
    ("Chat", "chat"),
    ("Inventory", "inventory"),
    ("Toggle fog", "fog"),
    ("Build", "inventory"), // Opens Classic's block selection screen.
    ("Save location", "saveLocation"),
    ("Load location", "loadLocation"),
];

impl Format {
    pub fn from_client(client: &Path) -> Result<Self> {
        let mut jar = ZipArchive::new(File::open(client)?)?;
        let mut labels = HashSet::new();
        for path in [
            "assets/minecraft/lang/en_us.json",
            "assets/minecraft/lang/en_us.lang",
            "assets/minecraft/lang/en_US.lang",
            "lang/en_US.lang",
        ] {
            if let Some(index) = jar.index_for_name(path) {
                let mut file = jar.by_index(index)?;
                if path.ends_with(".json") {
                    labels = serde_json::from_reader::<_, BTreeMap<String, IgnoredAny>>(file)?
                        .into_keys()
                        .collect();
                } else {
                    let mut bytes = Vec::new();
                    file.read_to_end(&mut bytes)?;
                    labels.extend(
                        String::from_utf8_lossy(&bytes)
                            .lines()
                            .filter_map(|l| l.split_once('=').map(|(k, _)| k.to_owned())),
                    );
                }
                break;
            }
        }
        let mut format = Self {
            fields: BTreeMap::new(),
            version: None,
            keys: if labels.contains("key.keyboard.unknown") {
                Keys::Names
            } else if labels.contains("key.unknown") {
                Keys::ShortNames
            } else {
                Keys::Numeric
            },
            sound_switches: false,
        };
        if let Some(index) = jar.index_for_name("version.json") {
            let metadata: serde_json::Value = serde_json::from_reader(jar.by_index(index)?)?;
            format.version = metadata
                .get("world_version")
                .or_else(|| metadata.pointer("/data_version/version"))
                .and_then(|v| v.as_u64())
                .and_then(|n| n.try_into().ok());
            format.actions(&labels);
            if labels.contains("options.fov") {
                format.fields.insert("fov".into(), "fov".into());
            }
        } else {
            // Old clients have no version.json. Their options class declares the actual
            // actions (translations can outlive a removed control), including pre-Beta names.
            let names = legacy_options_class(&mut jar)?;
            if format.keys == Keys::Numeric && !names.contains("key.attack") {
                format.keys = Keys::KeyboardOnly;
            }
            format.actions(&names);
            if names.contains("key.hotbar.") {
                for key in labels.iter().filter(|k| k.starts_with("key.hotbar.")) {
                    format.fields.insert(format!("key_{key}"), key.clone());
                }
            }
            if !names.contains("key.forward") {
                for &(local, action) in EARLY_ACTIONS
                    .iter()
                    .filter(|(local, _)| names.contains(*local))
                {
                    format
                        .fields
                        .insert(format!("key_{local}"), format!("key.{action}"));
                }
            }
            for (local, shared) in [
                ("music", "sound.music"),
                ("sound", "sound.master"),
                ("fov", "fov"),
            ] {
                if names.contains(local) {
                    format.fields.insert(local.into(), shared.into());
                }
            }
            format.sound_switches =
                format.fields.contains_key("sound") && !names.contains("parseFloat");
            format.version = names
                .iter()
                .find_map(|s| s.strip_prefix("version:")?.parse().ok());
        }
        for category in labels
            .iter()
            .filter_map(|s| s.strip_prefix("soundCategory."))
        {
            let shared = match category {
                "animals" => "neutral",
                "blocks" => "block",
                "mobs" => "hostile",
                "players" => "player",
                "records" => "record",
                name => name,
            };
            format.fields.insert(
                format!("soundCategory_{category}"),
                format!("sound.{shared}"),
            );
        }
        Ok(format)
    }

    fn actions(&mut self, names: &HashSet<String>) {
        for key in names.iter().filter(|k| {
            k.starts_with("key.")
                && !k.ends_with('.')
                && ![
                    "key.keyboard.",
                    "key.mouse.",
                    "key.categories.",
                    "key.category.",
                ]
                .iter()
                .any(|prefix| k.starts_with(prefix))
        }) {
            let action = match key.as_str() {
                "key.swapHands" => "key.swapOffhand",
                action => action,
            };
            self.fields.insert(format!("key_{key}"), action.to_owned());
        }
    }

    pub fn decode(&self, field: &str, value: &str) -> Option<String> {
        if field.starts_with("key.") {
            return self.keys.decode(value);
        }
        if self.sound_switches && field.starts_with("sound.") {
            return value
                .parse::<bool>()
                .ok()
                .map(|on| u8::from(on).to_string());
        }
        number(field, value).map(|n| n.to_string())
    }

    pub fn encode(&self, field: &str, value: &str) -> Option<String> {
        if field.starts_with("key.") {
            return self.keys.encode(value);
        }
        let n = number(field, value)?;
        if self.sound_switches && field.starts_with("sound.") {
            Some((n > 0.0).to_string())
        } else {
            Some(n.to_string())
        }
    }
}

fn number(field: &str, value: &str) -> Option<f64> {
    let value = value.parse().ok()?;
    let min = if field == "fov" { -1.0 } else { 0.0 };
    (min..=1.0).contains(&value).then_some(value)
}

fn legacy_options_class(jar: &mut ZipArchive<File>) -> Result<HashSet<String>> {
    let mut bytes = Vec::new();
    for i in 0..jar.len() {
        let mut file = jar.by_index(i)?;
        if !file.name().ends_with(".class") {
            continue;
        }
        bytes.clear();
        file.read_to_end(&mut bytes)?;
        if bytes.windows(11).any(|b| b == b"options.txt") {
            let names = class_strings(&bytes)
                .context("Не удалось прочитать строки класса настроек Minecraft")?;
            if names.contains("options.txt") && names.contains("key_") {
                return Ok(names);
            }
        }
    }
    Ok(HashSet::new()) // Some classic clients had no options file at all.
}

// Read only UTF-8 entries from the JVM constant pool; never load or execute client classes.
fn class_strings(class: &[u8]) -> Option<HashSet<String>> {
    let mut bytes = class.get(10..)?;
    let count = usize::from(u16::from_be_bytes(class.get(8..10)?.try_into().ok()?));
    let mut slot = 1;
    let mut strings = HashSet::new();
    while slot < count {
        let (&tag, rest) = bytes.split_first()?;
        bytes = rest;
        let size = match tag {
            1 => {
                let (len, rest) = bytes.split_at_checked(2)?;
                let len = u16::from_be_bytes(len.try_into().ok()?) as usize;
                let (text, rest) = rest.split_at_checked(len)?;
                if let Ok(text) = str::from_utf8(text) {
                    strings.insert(text.into());
                }
                bytes = rest;
                0
            }
            3 | 4 | 9..=12 | 17 | 18 => 4,
            5 | 6 => {
                slot += 1;
                8
            }
            7 | 8 | 16 | 19 | 20 => 2,
            15 => 3,
            _ => return None,
        };
        bytes = bytes.get(size..)?;
        slot += 1;
    }
    Some(strings)
}
