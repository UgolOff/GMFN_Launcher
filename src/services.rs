use crate::library::Library;
use anyhow::{Context, Result, ensure};
use keyring::{Entry, Error::NoEntry};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use uuid::Uuid;

// Launcher_MSA_CLIENT_ID in Prism Launcher's CMakeLists.txt (public desktop application).
const PRISM_MICROSOFT_CLIENT_ID: Uuid = uuid::uuid!("c36a9fb6-4f2a-41ff-90bd-ae7cc92031eb");

fn parse_microsoft_id(value: &str) -> Result<Uuid> {
    Uuid::parse_str(value.trim())
        .context("Нужен Application (client) ID приложения Microsoft Entra в формате UUID")
}

pub(crate) fn microsoft_login_id() -> Result<Uuid> {
    Service::Microsoft
        .supplied()
        .as_deref()
        .map_or(Ok(PRISM_MICROSOFT_CLIENT_ID), parse_microsoft_id)
}

pub(crate) fn credential(lib: &Library, name: impl std::fmt::Display) -> Result<Entry> {
    let root = lib.credential_root().canonicalize()?;
    let scope = Sha1::digest(root.as_os_str().as_encoded_bytes());
    Ok(Entry::new("GMFNLauncher", &format!("{name}:{scope:x}"))?)
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Service {
    Microsoft,
    Curseforge,
}

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Configuration {
    Supplied,
    Saved,
    Missing,
}

impl Service {
    fn variable(self) -> &'static str {
        match self {
            Self::Microsoft => "GMFN_MICROSOFT_CLIENT_ID",
            Self::Curseforge => "GMFN_CURSEFORGE_API_KEY",
        }
    }

    fn supplied(self) -> Option<String> {
        std::env::var(self.variable())
            .ok()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| match self {
                Self::Microsoft => option_env!("GMFN_MICROSOFT_CLIENT_ID")
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_owned),
                Self::Curseforge => None,
            })
    }

    fn read(self, lib: &Library) -> Result<Option<String>> {
        match credential(lib, self.variable())?.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(NoEntry) => Ok(None),
            Err(error) => {
                Err(error).context("Не удалось прочитать системное хранилище учётных данных")
            }
        }
    }

    pub fn configuration(self, lib: &Library) -> Result<Configuration> {
        Ok(if self.supplied().is_some() {
            Configuration::Supplied
        } else if self.read(lib)?.is_some() {
            Configuration::Saved
        } else if matches!(self, Self::Microsoft) {
            Configuration::Supplied
        } else {
            Configuration::Missing
        })
    }

    fn validate(self, value: &str) -> Result<String> {
        let value = value.trim();
        match self {
            Self::Microsoft => Ok(parse_microsoft_id(value)?.to_string()),
            Self::Curseforge => {
                ensure!(
                    !value.is_empty()
                        && value.len() <= 1024
                        && value.bytes().all(|b| b.is_ascii_graphic()),
                    "Некорректный ключ приложения CurseForge"
                );
                Ok(value.into())
            }
        }
    }

    pub(crate) fn value(self, lib: &Library) -> Result<String> {
        let value = match self.supplied() {
            Some(value) => value,
            None => match self.read(lib)? {
                Some(value) => value,
                None if matches!(self, Self::Microsoft) => {
                    return Ok(PRISM_MICROSOFT_CLIENT_ID.to_string());
                }
                None => anyhow::bail!(
                    "Для подключения CurseForge задайте GMFN_CURSEFORGE_API_KEY для приложения лаунчера"
                ),
            },
        };
        self.validate(&value)
    }

    pub fn configure(self, lib: &Library, value: Option<&str>) -> Result<()> {
        ensure!(
            self.supplied().is_none(),
            "Это подключение задано при сборке или в окружении лаунчера"
        );
        let entry = credential(lib, self.variable())?;
        if let Some(value) = value {
            entry.set_password(&self.validate(value)?)?;
        } else {
            match entry.delete_credential() {
                Ok(()) | Err(NoEntry) => (),
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }
}
