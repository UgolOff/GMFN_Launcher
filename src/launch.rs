use crate::accounts::{AccountKind, online_session};
use crate::catalog::{Mojang, VersionDetails};
use crate::game_options::GameOptions;
use crate::install::Assets;
use crate::library::{Library, PlayActivity};
use crate::manifest::{Argument, Platform, Values};
use crate::storage::relative;
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize)]
pub struct LaunchProgress {
    pub stage: std::borrow::Cow<'static, str>,
    pub completed: u64,
    pub total: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<FileProgress>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FileProgress {
    pub name: String,
    pub completed: u64,
    pub total: u64,
}

impl LaunchProgress {
    pub(crate) fn new(
        stage: impl Into<std::borrow::Cow<'static, str>>,
        completed: u64,
        total: u64,
    ) -> Self {
        Self {
            stage: stage.into(),
            completed,
            total,
            file: None,
        }
    }
}

/// Blocking: prepares verified files, starts Java and holds the instance lock until the game exits.
pub fn launch(library: &Library, id: Uuid, report: impl Fn(LaunchProgress) + Sync) -> Result<()> {
    launch_controlled(library, id, report, None)
}

pub fn launch_controlled(
    library: &Library,
    id: Uuid,
    report: impl Fn(LaunchProgress) + Sync,
    stop: Option<&AtomicBool>,
) -> Result<()> {
    launch_with_session(library, id, report, stop, |_| ())
}

pub struct RunningGame {
    pub pid: u32,
    pub version_id: String,
    pub loader_kind: Option<crate::loaders::LoaderKind>,
    pub game_dir: PathBuf,
    pub started_at: u64,
    assets: Assets,
}

impl RunningGame {
    pub fn open_language_asset(&self, language: &str) -> Result<Option<File>> {
        self.assets
            .open_object(&format!("minecraft/lang/{language}.json"))
    }
}

/// Calls `on_started` after Java starts, and drops its return value once the game exits.
pub fn launch_with_session<T>(
    library: &Library,
    id: Uuid,
    report: impl Fn(LaunchProgress) + Sync,
    stop: Option<&AtomicBool>,
    on_started: impl FnOnce(RunningGame) -> T,
) -> Result<()> {
    let started = std::time::Instant::now();
    let (folder, _lock) = library.lock_instance(id)?;
    let state = library.state()?;
    let instance = state.instance(id)?;
    let account = state.account(
        state
            .selected_account
            .context("Выберите профиль в разделе «Аккаунты»")?,
    )?;
    let game = folder.join("game");
    fs::create_dir_all(&game)?;
    let log = game.join("logs/launcher.log");
    fs::create_dir_all(game.join("logs"))?;
    let mut diagnostic = File::create(&log)?;
    let memory = instance.effective_memory_mib(&state.settings);
    writeln!(
        diagnostic,
        "Minecraft {}, -Xmx{memory}M ({})",
        instance.version_id,
        if instance.memory_mib.is_some() {
            "лимит сборки"
        } else {
            "общий лимит"
        }
    )?;
    drop(diagnostic);
    let timing = std::sync::Mutex::new((
        std::borrow::Cow::Borrowed("Подготовка"),
        std::time::Instant::now(),
    ));
    let report = |event: LaunchProgress| {
        if event.completed == 0 {
            let mut last = timing.lock().unwrap();
            if event.stage != last.0 {
                if let Ok(mut out) = File::options().append(true).open(&log) {
                    let _ = writeln!(out, "{}: {} мс", last.0, last.1.elapsed().as_millis());
                }
                *last = (event.stage.clone(), std::time::Instant::now());
            }
        }
        report(event);
    };
    let natives = tempfile::Builder::new()
        .prefix("natives-")
        .tempdir_in(&folder)?;

    report(LaunchProgress::new("Манифест версии", 0, 0));
    let mojang = Mojang::new(library.root())?;
    let entry = mojang.entry(&instance.version_id)?;
    let mut details = mojang.version_details(&entry)?;
    let supports_fullscreen_arg = details.main_class == "net.minecraft.client.main.Main";
    let legacy_fullscreen = details.main_class == "net.minecraft.launchwrapper.Launch"
        && state.settings.fullscreen == Some(true);
    let supports_authlib_injector = details.libraries.iter().any(|lib| {
        lib.name
            .strip_prefix("com.mojang:authlib:")
            .is_some_and(|version| !version.starts_with("1.3"))
    });
    let platform = Platform::current();
    let pool = rayon::ThreadPoolBuilder::new().num_threads(16).build()?;
    let (java, classpath, client, assets, loader) = pool.install(|| -> Result<_> {
        report(LaunchProgress::new("Подбор Java", 0, 0));
        let java = mojang.runtime(library.root(), &details.required_java(), &report)?;
        let total = details.downloads.client.size;
        let mut last = 0;
        report(LaunchProgress::new("Клиент Minecraft", 0, total));
        let client = mojang.cache_client(&details, |p| {
            if p.received_bytes == total || p.received_bytes - last >= 1024 * 1024 {
                report(LaunchProgress::new(
                    "Клиент Minecraft",
                    p.received_bytes,
                    total,
                ));
                last = p.received_bytes;
            }
        })?;
        let loader = instance
            .loader
            .as_ref()
            .map(|loader| {
                crate::loaders::prepare(
                    loader,
                    &folder,
                    &mut details,
                    &java,
                    &client.path,
                    &platform,
                    &report,
                )
            })
            .transpose()?;
        let mut jars = mojang.libraries(&details, &platform, natives.path(), &report)?;
        if let Some(loader) = &loader {
            jars.splice(0..0, loader.jars.iter().cloned());
            jars.push(loader.client.clone());
        } else {
            jars.push(client.path.clone());
        }
        if legacy_fullscreen {
            fs::write(
                natives.path().join("GmfnLegacyFullscreen.class"),
                include_bytes!("../assets/legacy/GmfnLegacyFullscreen.class"),
            )?;
            jars.push(natives.path().to_owned());
        }
        let assets = mojang.assets(&details.asset_index, &game, &report)?;
        Ok((
            java,
            std::env::join_paths(jars)?,
            client.path,
            assets,
            loader,
        ))
    })?;
    drop(pool);
    report(LaunchProgress::new("Параметры запуска", 0, 0));

    let (online, ely, ely_agent) = match account.kind {
        AccountKind::Microsoft => {
            report(LaunchProgress::new("Вход в Minecraft Services", 0, 0));
            (Some(online_session(library, account.id)?), None, None)
        }
        AccountKind::Ely => {
            report(LaunchProgress::new("Вход в Ely.by", 0, 0));
            let session = crate::accounts::ely_session(library, account.id)?;
            let agent = if supports_authlib_injector {
                report(LaunchProgress::new("Скины Ely.by", 0, 0));
                Some(crate::accounts::prepare_ely_agent(library.root())?)
            } else {
                None
            };
            (None, Some(session), agent)
        }
        AccountKind::Local => (None, None, None),
    };
    let nickname = if let Some(s) = &online {
        s.profile.name.as_str()
    } else if let Some(s) = &ely {
        s.name.as_str()
    } else {
        account.name.as_str()
    };
    let uuid = account.id.simple().to_string();
    let token = if let Some(s) = &online {
        s.credentials.access_token.as_str()
    } else if let Some(s) = &ely {
        s.access_token.as_str()
    } else {
        "0"
    };
    let has_token = online.is_some() || ely.is_some();
    let vars: HashMap<&str, OsString> = HashMap::from([
        ("auth_player_name", nickname.into()),
        ("auth_uuid", uuid.as_str().into()),
        (
            "auth_session",
            if has_token {
                format!("token:{token}:{uuid}").into()
            } else {
                "-".into()
            },
        ),
        ("auth_access_token", token.into()),
        (
            "user_type",
            if online.is_some() {
                "msa"
            } else if ely.is_some() {
                "mojang"
            } else {
                "legacy"
            }
            .into(),
        ),
        ("user_properties", "{}".into()),
        (
            "clientid",
            online
                .as_ref()
                .map_or("", |s| s.credentials.client_id.as_str())
                .into(),
        ),
        (
            "auth_xuid",
            online
                .as_ref()
                .map_or("", |s| s.credentials.xuid.as_str())
                .into(),
        ),
        (
            "version_name",
            loader
                .as_ref()
                .map_or(details.id.as_str(), |l| l.version.as_str())
                .into(),
        ),
        ("version_type", details.kind.as_str().into()),
        ("game_directory", game.as_os_str().into()),
        ("assets_root", assets.root.as_os_str().into()),
        ("assets_index_name", assets.index_name.as_str().into()),
        ("game_assets", assets.legacy.as_os_str().into()),
        ("classpath", classpath),
        ("natives_directory", natives.path().as_os_str().into()),
        (
            "library_directory",
            loader
                .as_ref()
                .map_or_else(|| mojang.cache.join("libraries"), |l| l.libraries.clone())
                .into_os_string(),
        ),
        (
            "classpath_separator",
            if cfg!(windows) { ";" } else { ":" }.into(),
        ),
        ("launcher_name", "GMFNLauncher".into()),
        ("launcher_version", env!("CARGO_PKG_VERSION").into()),
    ]);
    let (mut jvm, mut game_args) = arguments(&details, &platform)?;
    if let Some(extra) = loader.as_ref().and_then(|l| l.extra_arguments.as_ref()) {
        jvm.extend(matching(&extra.jvm, &platform)?);
        game_args.extend(matching(&extra.game, &platform)?);
    }
    if supports_fullscreen_arg && let Some(fullscreen) = state.settings.fullscreen {
        game_args.retain(|arg| *arg != "--fullscreen");
        if fullscreen {
            game_args.push("--fullscreen");
        }
    }
    let mut command = Command::new(&java);
    command.current_dir(&game);
    if let Some(agent) = &ely_agent {
        command.arg(format!(
            "-Dauthlibinjector.yggdrasil.prefetched={}",
            agent.prefetched
        ));
        let mut javaagent = OsString::from("-javaagent:");
        javaagent.push(&agent.jar);
        javaagent.push(format!("={}", crate::accounts::YGGDRASIL_ROOT));
        command.arg(javaagent);
    }
    if details.required_java().major_version >= 9 {
        command.arg("-Xlog:gc,safepoint:file=logs/gmfn-gc.log:time,uptime:filecount=2,filesize=1M");
    } else {
        command.args([
            "-Xloggc:logs/gmfn-gc.log",
            "-XX:+PrintGCDateStamps",
            "-XX:+PrintGCApplicationStoppedTime",
            "-XX:+UseGCLogFileRotation",
            "-XX:NumberOfGCLogFiles=2",
            "-XX:GCLogFileSize=1M",
        ]);
    }
    for arg in jvm {
        command.arg(expand(arg, &vars)?);
    }
    if let Some(logging) = details.logging.as_ref().map(|l| &l.client) {
        let file = &logging.file;
        let path = mojang
            .cache
            .join("logging")
            .join(relative(&file.file.sha1)?)
            .join(relative(&file.id)?);
        mojang.download(&file.file, &path)?;
        command.arg(expand(
            &logging.argument,
            &HashMap::from([("path", path.into_os_string())]),
        )?);
    }
    // A loader profile or the environment can supply an earlier heap limit. The selected limit wins.
    command.arg(format!("-Xmx{memory}M"));
    if legacy_fullscreen {
        command.arg("GmfnLegacyFullscreen");
    }
    command.arg(&details.main_class);
    for arg in game_args {
        command.arg(expand(arg, &vars)?);
    }
    let output = File::options().append(true).open(&log)?;
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x08000000);
    let mut suspicious = Vec::new();
    if instance.loader.is_some() {
        report(LaunchProgress::new("Проверка модов", 0, 0));
        suspicious = crate::content::sharing::check_before_launch(library, id, &folder)?;
    }
    report(LaunchProgress::new(
        if suspicious.is_empty() {
            std::borrow::Cow::Borrowed("Настройки игры")
        } else {
            // The check is advisory: unknown JARs start too, the player can review them later.
            std::borrow::Cow::Owned(format!(
                "Настройки игры · модов вне каталога: {} — меню «Проверить моды»",
                suspicious.len()
            ))
        },
        0,
        0,
    ));
    let options = GameOptions::prepare(library, &game, &client, &entry.id, &entry.release_time)?;
    if let Some(fullscreen) = state.settings.fullscreen {
        crate::game_options::set_fullscreen(&game, fullscreen)?;
    }
    command
        .stdin(Stdio::null())
        .env_remove("GMFN_CURSEFORGE_API_KEY");
    if has_token {
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
    } else {
        command
            .stderr(output.try_clone()?)
            .stdout(output.try_clone()?);
    }
    writeln!(
        &output,
        "До запуска Java: {} мс",
        started.elapsed().as_millis()
    )?;
    let latest = game.join("logs/latest.log");
    let previous = log_tail(&latest);
    let mut child = command
        .spawn()
        .with_context(|| format!("Не удалось запустить {}", java.display()))?;
    let playing = Instant::now();
    let launched_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let session = on_started(RunningGame {
        pid: child.id(),
        version_id: instance.version_id.clone(),
        loader_kind: instance.loader.as_ref().map(|loader| loader.kind),
        game_dir: game,
        started_at: launched_at / 1000,
        assets,
    });
    let recorded = library.update(|state| {
        let activity = state
            .play_activity
            .entry(id)
            .or_insert_with(|| PlayActivity {
                version_id: instance.version_id.clone(),
                launches: 0,
                duration_ms: 0,
                last_launch: 0,
            });
        activity.launches += 1;
        activity.last_launch = launched_at;
        Ok(())
    });
    report(LaunchProgress::new("Minecraft запущен", 0, 0));
    let game_exited = AtomicBool::new(false);
    let (status, stopped) = std::thread::scope(|scope| -> Result<_> {
        // Even a wait/kill error or unwind must let the scoped readers finish.
        let _signal = DrainOnDrop(&game_exited);
        let exited = &game_exited;
        let logs = if let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take())
        {
            let error_log = output.try_clone()?;
            Some((
                scope.spawn(move || redact_pipe(stdout, output, token, exited)),
                scope.spawn(move || redact_pipe(stderr, error_log, token, exited)),
            ))
        } else {
            None
        };
        let waited = (|| -> Result<_> {
            let mut stopped = false;
            let status = if let Some(stop) = stop {
                loop {
                    if let Some(status) = child.try_wait()? {
                        break status;
                    }
                    if stop.load(Ordering::Relaxed) {
                        child.kill()?;
                        stopped = true;
                        break child.wait()?;
                    }
                    std::thread::sleep(Duration::from_millis(200));
                }
            } else {
                child.wait()?
            };
            Ok((status, stopped))
        })();
        game_exited.store(true, Ordering::Release);
        drop(session);
        let drained = (|| -> Result<()> {
            if let Some((stdout, stderr)) = logs {
                for reader in [stdout, stderr] {
                    reader
                        .join()
                        .map_err(|_| anyhow::anyhow!("Ошибка чтения журнала Minecraft"))??;
                }
            }
            Ok(())
        })();
        let outcome = waited?;
        drained?;
        Ok(outcome)
    })?;
    let activity = recorded.and_then(|()| {
        library.update(|state| {
            state
                .play_activity
                .get_mut(&id)
                .context("Запись запуска не найдена")?
                .duration_ms += playing.elapsed().as_millis() as u64;
            Ok(())
        })
    });
    if stopped {
        return activity;
    }
    if !status.success() {
        let diagnostics = incompatibility_diagnostics(&log, &latest, previous);
        if !diagnostics.is_empty() {
            return Err(ModFailure { diagnostics, log }.into());
        }
    }
    ensure!(
        status.success(),
        "Minecraft {} завершился с ошибкой ({status}). Журнал: {}",
        details.id,
        log.display()
    );
    if let Some(options) = options {
        options
            .finish(library)
            .context("Не удалось сохранить общие настройки Minecraft")?;
    }
    activity.context("Не удалось сохранить статистику Minecraft")
}

#[derive(Debug)]
pub struct ModFailure {
    pub(crate) diagnostics: Vec<String>,
    log: std::path::PathBuf,
}

impl std::fmt::Display for ModFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Несовместимые версии модов:\n{}\nЖурнал: {}",
            self.diagnostics.join("\n"),
            self.log.display()
        )
    }
}
impl std::error::Error for ModFailure {}

fn log_tail(path: &std::path::Path) -> Option<(u64, Vec<u8>)> {
    use std::io::{Seek, SeekFrom};
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(262_144)))
        .ok()?;
    let mut bytes = Vec::new();
    file.take(262_144).read_to_end(&mut bytes).ok()?;
    Some((len, bytes))
}

fn incompatibility_diagnostics(
    log: &std::path::Path,
    latest: &std::path::Path,
    previous: Option<(u64, Vec<u8>)>,
) -> Vec<String> {
    let mut result = Vec::new();
    for (path, old) in [(log, None), (latest, previous)] {
        let Some((len, bytes)) = log_tail(path) else {
            continue;
        };
        let mut bytes = bytes.as_slice();
        if let Some((old_len, tail)) = old
            && len >= old_len
        {
            let overlap = bytes.len().saturating_sub((len - old_len) as usize);
            if tail.ends_with(&bytes[..overlap]) {
                bytes = &bytes[overlap..];
            }
        }
        for line in String::from_utf8_lossy(bytes).lines() {
            let lower = line.to_ascii_lowercase();
            if (lower.contains("requires") && (lower.contains("version") || lower.contains("mod ")))
                || lower.contains("expected range:")
                || lower.contains("replace mod ")
                || lower.contains("depends on ")
                || lower.contains("currently, ")
            {
                let line: String = line.trim().chars().take(1200).collect();
                if !result.contains(&line) {
                    result.push(line);
                }
                if result.len() >= 64 {
                    return result;
                }
            }
        }
    }
    result
}

struct DrainOnDrop<'a>(&'a AtomicBool);
impl Drop for DrainOnDrop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

enum PipeRead {
    Ready(usize),
    Pending,
    Retry,
    Eof,
}

trait LogPipe {
    /// Only read when a pipe has buffered data or EOF; never wait for the next writer.
    fn read_available(&mut self, buffer: &mut [u8]) -> io::Result<PipeRead>;
}

fn read_ready(input: &mut impl Read, buffer: &mut [u8]) -> io::Result<PipeRead> {
    match input.read(buffer) {
        Ok(0) => Ok(PipeRead::Eof),
        Ok(n) => Ok(PipeRead::Ready(n)),
        Err(error) if error.kind() == io::ErrorKind::Interrupted => Ok(PipeRead::Retry),
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(PipeRead::Pending),
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(PipeRead::Eof),
        Err(error) => Err(error),
    }
}

#[cfg(windows)]
impl<T: Read + std::os::windows::io::AsRawHandle> LogPipe for T {
    fn read_available(&mut self, buffer: &mut [u8]) -> io::Result<PipeRead> {
        use windows_sys::Win32::Foundation::{ERROR_BROKEN_PIPE, ERROR_PIPE_NOT_CONNECTED};
        use windows_sys::Win32::System::Pipes::PeekNamedPipe;
        let mut available = 0u32;
        // This is the unique reader of the anonymous child pipe. Reading at most the
        // reported bytes cannot block waiting for a descendant to produce more data.
        let ok = unsafe {
            PeekNamedPipe(
                self.as_raw_handle(),
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                &mut available,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error().is_some_and(|code| {
                code == ERROR_BROKEN_PIPE as i32 || code == ERROR_PIPE_NOT_CONNECTED as i32
            }) {
                return Ok(PipeRead::Eof);
            }
            return Err(error);
        }
        if available == 0 {
            return Ok(PipeRead::Pending);
        }
        let count = buffer.len().min(available as usize);
        read_ready(self, &mut buffer[..count])
    }
}

#[cfg(unix)]
impl<T: Read + std::os::fd::AsRawFd> LogPipe for T {
    fn read_available(&mut self, buffer: &mut [u8]) -> io::Result<PipeRead> {
        let mut descriptor = libc::pollfd {
            fd: self.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let ready = unsafe { libc::poll(&mut descriptor, 1, 0) };
        if ready < 0 {
            let error = io::Error::last_os_error();
            return if error.kind() == io::ErrorKind::Interrupted {
                Ok(PipeRead::Retry)
            } else {
                Err(error)
            };
        }
        if ready == 0 {
            return Ok(PipeRead::Pending);
        }
        if descriptor.revents & libc::POLLNVAL != 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid log pipe"));
        }
        read_ready(self, buffer)
    }
}

struct RedactingLines<'a, W> {
    pending: Vec<u8>,
    output: W,
    token: &'a str,
}

impl<'a, W: Write> RedactingLines<'a, W> {
    fn new(output: W, token: &'a str) -> Self {
        Self { pending: Vec::new(), output, token }
    }
    fn emit(&mut self) -> io::Result<()> {
        writeln!(
            self.output,
            "{}",
            String::from_utf8_lossy(&self.pending).replace(self.token, "[скрыто]")
        )?;
        self.pending.clear();
        Ok(())
    }
    fn feed(&mut self, bytes: &[u8]) -> io::Result<()> {
        for segment in bytes.split_inclusive(|&byte| byte == b'\n') {
            if segment.ends_with(b"\n") {
                self.pending.extend_from_slice(&segment[..segment.len() - 1]);
                self.emit()?;
            } else {
                self.pending.extend_from_slice(segment);
            }
        }
        Ok(())
    }
    fn finish(mut self) -> io::Result<()> {
        if !self.pending.is_empty() {
            self.emit()?;
        }
        Ok(())
    }
}

fn redact_pipe(
    mut input: impl LogPipe,
    output: impl Write,
    token: &str,
    game_exited: &AtomicBool,
) -> io::Result<()> {
    const IDLE: Duration = Duration::from_millis(20);
    const DRAIN_LIMIT: Duration = Duration::from_millis(500);
    let mut redactor = RedactingLines::new(output, token);
    let mut buffer = [0u8; 8192];
    let mut deadline = None;
    loop {
        if game_exited.load(Ordering::Acquire) {
            let deadline = *deadline.get_or_insert_with(|| Instant::now() + DRAIN_LIMIT);
            if Instant::now() >= deadline {
                break;
            }
        }
        match input.read_available(&mut buffer)? {
            PipeRead::Ready(n) => redactor.feed(&buffer[..n])?,
            PipeRead::Retry => continue,
            PipeRead::Eof => break,
            PipeRead::Pending if deadline.is_some() => break,
            PipeRead::Pending => std::thread::sleep(IDLE),
        }
    }
    redactor.finish()
}

#[cfg(test)]
fn redact_log(mut input: impl Read, output: impl Write, token: &str) -> io::Result<()> {
    let mut redactor = RedactingLines::new(output, token);
    let mut buffer = [0u8; 8192];
    loop {
        let count = input.read(&mut buffer)?;
        if count == 0 {
            return redactor.finish();
        }
        redactor.feed(&buffer[..count])?;
    }
}

fn arguments<'a>(
    details: &'a VersionDetails,
    platform: &Platform,
) -> Result<(Vec<&'a str>, Vec<&'a str>)> {
    if let Some(args) = &details.arguments {
        return Ok((
            matching(&args.jvm, platform)?,
            matching(&args.game, platform)?,
        ));
    }
    let legacy = details
        .minecraft_arguments
        .as_ref()
        .context("Манифест не содержит аргументов запуска")?;
    let mut jvm = vec![
        "-Djava.library.path=${natives_directory}",
        "-cp",
        "${classpath}",
    ];
    if platform.os == "osx" {
        jvm.push("-XstartOnFirstThread");
    }
    Ok((jvm, legacy.split_ascii_whitespace().collect()))
}

fn matching<'a>(args: &'a [Argument], platform: &Platform) -> Result<Vec<&'a str>> {
    let mut result = Vec::new();
    for arg in args {
        match arg {
            Argument::Single(value) => result.push(value.as_str()),
            Argument::Conditional { rules, value } if platform.allows(rules.as_deref())? => {
                match value {
                    Values::Single(value) => result.push(value),
                    Values::Multiple(values) => result.extend(values.iter().map(String::as_str)),
                }
            }
            _ => (),
        }
    }
    Ok(result)
}

// Substitute after tokenization: paths and player-supplied text are always a single OS argument.
fn expand(mut template: &str, vars: &HashMap<&str, OsString>) -> Result<OsString> {
    let mut result = OsString::new();
    while let Some((before, rest)) = template.split_once("${") {
        let (key, after) = rest
            .split_once('}')
            .context("Незакрытый параметр запуска")?;
        result.push(before);
        result.push(
            vars.get(key)
                .with_context(|| format!("Неизвестный параметр запуска: {key}"))?,
        );
        template = after;
    }
    result.push(template);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_drain_finishes_with_an_inherited_writer_still_open() -> Result<()> {
        let (reader, mut inherited_writer) = std::io::pipe()?;
        inherited_writer.write_all(b"first example-secret\nlast example-secret")?;
        let (send, receive) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let mut output = Vec::new();
            let exited = AtomicBool::new(true);
            let result = redact_pipe(reader, &mut output, "example-secret", &exited)
                .map(|()| output);
            let _ = send.send(result);
        });
        // A still-open descendant must not be required to close its writer. If broken,
        // close the test pipe before joining so the regression fails rather than hangs.
        let drained = receive.recv_timeout(Duration::from_secs(3));
        drop(inherited_writer);
        worker.join().map_err(|_| anyhow::anyhow!("log reader panicked"))?;
        let output = String::from_utf8(drained.context("log drain waited for inherited writer")??)?;
        assert_eq!(output, "first [скрыто]\nlast [скрыто]\n");
        Ok(())
    }

    #[test]
    fn log_redaction_spans_reads_and_final_partial_line() -> Result<()> {
        let mut output = Vec::new();
        let mut redactor = RedactingLines::new(&mut output, "example-secret");
        redactor.feed(b"normal\nexample-")?;
        redactor.feed(b"secret\nlast example-")?;
        redactor.feed(b"secret")?;
        redactor.finish()?;
        assert_eq!(String::from_utf8(output)?, "normal\n[скрыто]\nlast [скрыто]\n");
        Ok(())
    }

    #[test]
    fn diagnostics_ignore_old_latest_log() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let log = dir.path().join("launcher.log");
        let latest = dir.path().join("latest.log");
        let old = "Mod old requires example version 1\n";
        fs::write(&latest, old)?;
        let previous = log_tail(&latest);
        assert!(incompatibility_diagnostics(&log, &latest, previous.clone()).is_empty());
        let fresh = "Mod fresh requires example version 2";
        fs::write(&latest, format!("{old}{fresh}"))?;
        assert_eq!(
            incompatibility_diagnostics(&log, &latest, previous.clone()),
            [fresh]
        );
        fs::write(&latest, fresh)?;
        assert_eq!(
            incompatibility_diagnostics(&log, &latest, previous),
            [fresh]
        );
        Ok(())
    }

    #[test]
    fn offline_identity_and_paths_match_the_java_client() -> Result<()> {
        assert_eq!(
            crate::accounts::offline_uuid("Steve").to_string(),
            "5627dd98-e6be-3c21-b8a8-e92344183641"
        );
        let vars = HashMap::from([("dir", "Мои сборки/${name}".into())]);
        assert_eq!(
            expand("-Dpath=${dir}/game", &vars)?,
            "-Dpath=Мои сборки/${name}/game"
        );
        assert!(expand("${unknown}", &vars).is_err());
        let mut output = Vec::new();
        redact_log(
            b"args --accessToken example-secret\nSession: token:example-secret:uuid\n".as_slice(),
            &mut output,
            "example-secret",
        )?;
        assert!(!String::from_utf8(output)?.contains("example-secret"));
        Ok(())
    }
}
