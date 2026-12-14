use anyhow::{Context, Result, bail};
use gmfn_launcher::catalog::{Mojang, VersionCatalog};
use gmfn_launcher::content::{self, Source};
use gmfn_launcher::content::{migration, prism, sharing};
use gmfn_launcher::java;
use gmfn_launcher::launch::launch;
use gmfn_launcher::library::Library;
use gmfn_launcher::loaders::{LoaderKind, resolve};
use gmfn_launcher::services::Service;
use serde::Serialize;
use std::io::{IsTerminal, Read};
use std::{env, io};
use uuid::Uuid;

const USAGE: &str = "GMFN Launcher (без GUI)
  status
  catalog
  info <версия>
  java <версия>
  add <версия> [название]
  add-loader <версия> <fabric|forge|neoforge|quilt> [название]
  migrate <ID сборки> <версия> <vanilla|fabric|forge|neoforge|quilt> [название]
  cache-client <ID сборки>
  nickname <ник>
  launch <ID сборки>
  share <ID сборки> [путь для ZIP локальных файлов]
  preview-pack <ссылка или ->
  import-pack <ссылка или -> [ZIP отправителя или локальные JAR/ZIP…]
  import-prism <папка сборки или ZIP>
  review-mods <ID сборки>
  trust-mod <ID сборки> <имя файла> <SHA-512>
  curseforge status
  curseforge save-key  (ключ из стандартного ввода)
  curseforge search <ID сборки> <mod|shader|resourcepack> <запрос> [смещение]
  curseforge versions <ID сборки> <тип> <ID проекта> [смещение]
  curseforge install <ID сборки> <тип> <ID проекта> <ID файла>
GMFN_DATA_DIR задаёт отдельную папку данных для проверки.";

fn print_json(value: &impl Serialize) -> Result<()> {
    serde_json::to_writer_pretty(io::stdout().lock(), value)?;
    println!();
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    if args.is_empty() || matches!(args.as_slice(), ["help" | "--help" | "-h"]) {
        println!("{USAGE}");
        return Ok(());
    }
    let library = Library::open_configured()?;
    match args.as_slice() {
        ["share", id, archive @ ..] if archive.len() <= 1 => {
            let shared = sharing::export_with_archive(&library, Uuid::parse_str(id)?, || {
                archive.first().map(std::path::PathBuf::from)
            })?;
            if let Some(path) = shared.archive {
                eprintln!("ZIP для получателя: {}", path.display());
            } else if shared.pack.needs_local_files() {
                eprintln!(
                    "В сборке есть локальные файлы. Чтобы подготовить их для получателя, укажите путь ZIP после ID."
                );
            }
            println!("{}", shared.link);
            return Ok(());
        }
        [action @ ("preview-pack" | "import-pack"), value, files @ ..] => {
            let mut link = value.to_string();
            if *value == "-" {
                link.clear();
                io::stdin()
                    .lock()
                    .take(sharing::MAX_LINK as u64 + 2)
                    .read_to_string(&mut link)?;
            }
            return match *action {
                "preview-pack" if files.is_empty() => {
                    print_json(&sharing::preview_in(&library, &link)?)
                }
                "import-pack" => print_json(&sharing::import(
                    &library,
                    &link,
                    &files
                        .iter()
                        .map(std::path::PathBuf::from)
                        .collect::<Vec<_>>(),
                )?),
                _ => bail!("{USAGE}"),
            };
        }
        ["review-mods", id] => {
            return print_json(&sharing::review_mods(&library, Uuid::parse_str(id)?)?);
        }
        ["import-prism", path] => {
            return print_json(&prism::import(&library, std::path::Path::new(path))?);
        }
        ["migrate", id, version, loader, tail @ ..] if tail.len() <= 1 => {
            let loader = (*loader != "vanilla")
                .then(|| serde_json::from_value(serde_json::Value::String(loader.to_string())))
                .transpose()?;
            return print_json(&migration::migrate(
                &library,
                Uuid::parse_str(id)?,
                version,
                loader,
                tail.first().copied(),
                |p| {
                    eprintln!("{}", p.stage);
                },
            )?);
        }
        ["trust-mod", id, name, hash] => {
            return sharing::trust_mod(&library, Uuid::parse_str(id)?, name, hash);
        }
        ["status"] => return print_json(&library.state()?),
        ["curseforge", "status"] => {
            return print_json(&Service::Curseforge.configuration(&library)?);
        }
        ["curseforge", "save-key"] => {
            let input = io::stdin();
            anyhow::ensure!(
                !input.is_terminal(),
                "Передайте ключ через стандартный ввод без вывода на экран"
            );
            let mut value = String::new();
            input.lock().take(1027).read_to_string(&mut value)?;
            anyhow::ensure!(value.len() <= 1026, "Слишком длинный ключ CurseForge");
            Service::Curseforge.configure(&library, Some(&value))?;
            return print_json(&Service::Curseforge.configuration(&library)?);
        }
        ["curseforge", action, id, kind, value, rest @ ..] => {
            let id = Uuid::parse_str(id).context("Ожидался UUID сборки")?;
            let kind = serde_json::from_value(serde_json::Value::String(kind.to_string()))
                .context("Тип дополнения: mod, shader или resourcepack")?;
            return match (*action, rest) {
                ("search" | "versions", [] | [_]) => {
                    let offset = rest.first().map(|s| s.parse()).transpose()?.unwrap_or(0);
                    if *action == "search" {
                        print_json(&content::search(
                            &library,
                            id,
                            Source::Curseforge,
                            kind,
                            value,
                            offset,
                        )?)
                    } else {
                        print_json(&content::curseforge_versions(
                            &library, id, kind, value, offset,
                        )?)
                    }
                }
                ("install", [version]) => print_json(&content::install_with_version(
                    &library,
                    id,
                    Source::Curseforge,
                    kind,
                    value,
                    Some(version),
                )?),
                _ => bail!("{USAGE}"),
            };
        }
        ["nickname", name] => return library.set_local_nickname(Some(name)),
        ["launch", id] => {
            return launch(&library, Uuid::parse_str(id)?, |p| {
                if p.total == 0 {
                    eprintln!("{}", p.stage);
                } else {
                    eprintln!("{}: {}/{}", p.stage, p.completed, p.total);
                }
            });
        }
        _ => (),
    }
    let mojang = Mojang::new(library.root())?;
    let catalog = || -> Result<VersionCatalog> {
        let snapshot = mojang.catalog()?;
        if let Some(reason) = snapshot.refresh_error {
            eprintln!("Используется сохранённый каталог: {reason}");
        }
        Ok(snapshot.catalog)
    };
    match args.as_slice() {
        ["catalog"] => {
            let settings = library.state()?.settings;
            print_json(&catalog()?.visible(&settings.filters).collect::<Vec<_>>())
        }
        ["info", version] => print_json(&mojang.version_details(catalog()?.find(version)?)?),
        ["java", version] => {
            let details = mojang.version_details(catalog()?.find(version)?)?;
            let required = details.required_java();
            let executable = java::find_compatible(library.root(), &required)?;
            print_json(&serde_json::json!({ "required": required, "executable": executable }))
        }
        ["add", version, ..] if args.len() <= 3 => {
            print_json(&library.add_instance(catalog()?.find(version)?, args.get(2).copied())?)
        }
        ["add-loader", version, kind, ..] if args.len() <= 4 => {
            let entry = mojang.entry(version)?;
            let kind: LoaderKind =
                serde_json::from_value(serde_json::Value::String(kind.to_string()))?;
            print_json(&library.add_with_loader(
                &entry,
                args.get(3).copied(),
                Some(resolve(kind, version)?),
            )?)
        }
        ["cache-client", id] => {
            let state = library.state()?;
            let instance = state.instance(Uuid::parse_str(id).context("Ожидался UUID сборки")?)?;
            let details = mojang.version_details(catalog()?.find(&instance.version_id)?)?;
            print_json(&mojang.cache_client(&details, |_| {})?)
        }
        _ => bail!("{USAGE}"),
    }
}
