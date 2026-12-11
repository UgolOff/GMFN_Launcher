use crate::catalog::Artifact;
use anyhow::{Context, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, env, process::Command};

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct NamedArtifact {
    pub id: String,
    #[serde(flatten)]
    pub file: Artifact,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Logging {
    pub client: LogConfig,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct LogConfig {
    pub argument: String,
    pub file: NamedArtifact,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct GameLibrary {
    pub name: String,
    pub downloads: LibraryDownloads,
    pub rules: Option<Vec<Rule>>,
    #[serde(default)]
    pub natives: BTreeMap<String, String>,
    #[serde(default)]
    pub extract: Extract,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct Extract {
    #[serde(default)]
    pub exclude: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct LibraryDownloads {
    pub artifact: Option<LibraryFile>,
    #[serde(default)]
    pub classifiers: BTreeMap<String, LibraryFile>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct LibraryFile {
    pub path: String,
    #[serde(flatten)]
    pub file: Artifact,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Arguments {
    #[serde(default)]
    pub jvm: Vec<Argument>,
    #[serde(default)]
    pub game: Vec<Argument>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum Argument {
    Single(String),
    Conditional {
        rules: Option<Vec<Rule>>,
        value: Values,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum Values {
    Single(String),
    Multiple(Vec<String>),
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Rule {
    action: Action,
    os: Option<OsRule>,
    #[serde(default)]
    features: BTreeMap<String, bool>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Action {
    Allow,
    Disallow,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OsRule {
    name: Option<String>,
    arch: Option<String>,
    version: Option<String>,
    version_range: Option<VersionRange>,
}

#[derive(Debug, Serialize, Deserialize)]
struct VersionRange {
    min: Option<String>,
    max: Option<String>,
}

pub(crate) struct Platform {
    pub os: &'static str,
    arch: &'static str,
    version: String,
}

impl Platform {
    pub fn current() -> Self {
        let os = match env::consts::OS {
            "macos" => "osx",
            os => os,
        };
        let mut command = match os {
            "windows" => {
                let mut c = Command::new("cmd.exe");
                c.args(["/d", "/c", "ver"]);
                c
            }
            "osx" => {
                let mut c = Command::new("sw_vers");
                c.arg("-productVersion");
                c
            }
            _ => {
                let mut c = Command::new("uname");
                c.arg("-r");
                c
            }
        };
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut command, 0x08000000);
        let version = command
            .output()
            .ok()
            .and_then(|output| {
                String::from_utf8_lossy(&output.stdout)
                    .split(|c: char| !c.is_ascii_digit() && c != '.')
                    .find(|part| part.contains('.') && part.len() > 1)
                    .map(str::to_owned)
            })
            .unwrap_or_default();
        Self {
            os,
            arch: env::consts::ARCH,
            version,
        }
    }

    pub fn allows(&self, rules: Option<&[Rule]>) -> Result<bool> {
        let Some(rules) = rules else { return Ok(true) };
        let mut allow = false;
        for rule in rules {
            // The local profile has none of Mojang's optional demo, resolution or quick-play features.
            if rule.features.values().any(|enabled| *enabled) {
                continue;
            }
            if let Some(os) = &rule.os {
                if os.name.as_deref().is_some_and(|name| name != self.os)
                    || os.arch.as_deref().is_some_and(|arch| match arch {
                        "amd64" | "x64" => self.arch != "x86_64",
                        "arm64" => self.arch != "aarch64",
                        _ => arch != self.arch,
                    })
                {
                    continue;
                }
                if let Some(pattern) = &os.version
                    && !Regex::new(pattern)
                        .context("Некорректное правило версии ОС")?
                        .is_match(&self.version)
                {
                    continue;
                }
                if let Some(range) = &os.version_range {
                    let version = version_parts(&self.version);
                    if range
                        .min
                        .as_ref()
                        .is_some_and(|v| version < version_parts(v))
                        || range
                            .max
                            .as_ref()
                            .is_some_and(|v| version >= version_parts(v))
                    {
                        continue;
                    }
                }
            }
            allow = matches!(rule.action, Action::Allow);
        }
        Ok(allow)
    }
}

fn version_parts(version: &str) -> Vec<u32> {
    version
        .split('.')
        .filter_map(|part| part.parse().ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_matching_rule_wins_and_unsupported_features_are_off() -> Result<()> {
        let rules: Vec<Rule> = serde_json::from_str(
            r#"[
            {"action":"allow"}, {"action":"disallow","os":{"name":"osx","version":"^10\\.5"}},
            {"action":"disallow","os":{"arch":"x86"}},
            {"action":"disallow","features":{"is_demo_user":true}}
        ]"#,
        )?;
        let mut platform = Platform {
            os: "windows",
            arch: "x86_64",
            version: "10.0".into(),
        };
        assert!(platform.allows(Some(&rules))?);
        platform.arch = "x86";
        assert!(!platform.allows(Some(&rules))?);
        assert!(!platform.allows(Some(&[]))?);
        assert!(platform.allows(None)?);
        Ok(())
    }
}
