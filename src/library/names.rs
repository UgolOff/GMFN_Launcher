use super::{Instance, Library, LibraryState};
use anyhow::{Result, ensure};
use std::{collections::HashSet, fmt, fs};
use uuid::Uuid;

#[derive(Debug)]
pub struct NameConflict {
    pub suggestion: String,
}

impl fmt::Display for NameConflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Название сборки или её папки уже занято. Используйте «{}» или введите другое название.",
            self.suggestion
        )
    }
}

impl std::error::Error for NameConflict {}

fn directory_name(name: &str) -> String {
    const RUSSIAN: [&str; 32] = [
        "a", "b", "v", "g", "d", "e", "zh", "z", "i", "y", "k", "l", "m", "n", "o", "p", "r", "s",
        "t", "u", "f", "kh", "ts", "ch", "sh", "shch", "", "y", "", "e", "yu", "ya",
    ];
    let mut result = String::new();
    for c in name.chars() {
        let latin = match c {
            'А'..='Я' => RUSSIAN[c as usize - 'А' as usize],
            'а'..='я' => RUSSIAN[c as usize - 'а' as usize],
            'ё' | 'Ё' => "yo",
            _ => {
                // Java classpaths also reserve ';' on Windows and ':' on Unix.
                let safe = c.is_ascii() && !c.is_ascii_control() && !"/\\:;*?\"<>|".contains(c);
                result.push(if safe { c } else { '_' });
                continue;
            }
        };
        let start = result.len();
        result.push_str(latin);
        if c.is_uppercase() && !latin.is_empty() {
            result[start..start + 1].make_ascii_uppercase();
        }
    }
    let mut result = result.trim_matches(['.', ' ']).to_owned();
    if result.is_empty() {
        return "Instance".into();
    }
    let stem = result
        .split('.')
        .next()
        .unwrap()
        .trim_end()
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit())
    {
        result.insert(0, '_');
    }
    // Keep the end (including a numbering suffix) for very long transliterations.
    if result.len() > 240 {
        result.replace_range(210..result.len() - 24, "_");
    }
    result
}

impl Instance {
    pub(super) fn directory(&self) -> Result<String> {
        match &self.directory_name {
            Some(name) => {
                ensure!(
                    !name.is_empty() && directory_name(name) == *name,
                    "Некорректное имя папки сборки"
                );
                Ok(name.clone())
            }
            None => Ok(self.id.to_string()), // Libraries created before named folders.
        }
    }
}

impl Library {
    pub(super) fn available_directory(
        &self,
        state: &LibraryState,
        name: &str,
        except: Option<Uuid>,
    ) -> Result<String> {
        let mut occupied = HashSet::new();
        let mut own_directory = None;
        for instance in &state.instances {
            let directory = instance.directory()?.to_ascii_lowercase();
            if Some(instance.id) == except {
                own_directory = Some(directory);
            } else {
                occupied.insert(directory);
                occupied.insert(directory_name(&instance.name).to_ascii_lowercase());
            }
        }
        for entry in fs::read_dir(self.root.join("instances"))? {
            let directory = entry?.file_name().to_string_lossy().to_ascii_lowercase();
            if Some(&directory) != own_directory.as_ref() {
                occupied.insert(directory);
            }
        }
        let directory = directory_name(name);
        if !occupied.contains(&directory.to_ascii_lowercase()) {
            return Ok(directory);
        }
        let base = name
            .strip_suffix(')')
            .and_then(|s| s.rsplit_once(" ("))
            .filter(|(_, number)| !number.is_empty() && number.bytes().all(|n| n.is_ascii_digit()))
            .map_or(name, |(base, _)| base);
        for number in 1.. {
            let suffix = format!(" ({number})");
            let mut suggestion: String = base.chars().take(128 - suffix.len()).collect();
            suggestion.push_str(&suffix);
            if !occupied.contains(&directory_name(&suggestion).to_ascii_lowercase()) {
                return Err(NameConflict { suggestion }.into());
            }
        }
        unreachable!()
    }
}
