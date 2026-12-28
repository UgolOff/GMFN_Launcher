mod ipc;
#[cfg(windows)]
mod minecraft_window;

use anyhow::Result;
use gmfn_launcher::launch::RunningGame;
use gmfn_launcher::library::{Library, LibraryState};
use gmfn_launcher::loaders::LoaderKind;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::watch;
use tokio::time::{self, MissedTickBehavior};

const APPLICATION_ID: &str = "1580608693580603394";

#[derive(Default)]
struct State {
    enabled: bool,
    games: Vec<Arc<RunningGame>>,
}

pub(crate) struct Presence {
    updates: watch::Sender<State>,
    settings: Mutex<()>,
}

impl Presence {
    pub(crate) fn start() -> Self {
        let (updates, receiver) = watch::channel(State::default());
        tauri::async_runtime::spawn(run(receiver));
        Self {
            updates,
            settings: Mutex::new(()),
        }
    }

    pub(crate) fn sync_settings(
        &self,
        read: impl FnOnce(&Library) -> Result<LibraryState>,
    ) -> Result<LibraryState> {
        let _lock = self.settings.lock().unwrap();
        let library = read(&Library::open_configured()?)?;
        let enabled = library.settings.discord_rpc;
        self.updates.send_if_modified(|state| {
            let changed = state.enabled != enabled;
            state.enabled = enabled;
            changed
        });
        Ok(library)
    }

    pub(crate) fn playing(&self, game: RunningGame) -> Session {
        let game = Arc::new(game);
        self.updates
            .send_modify(|state| state.games.push(game.clone()));
        Session {
            updates: self.updates.clone(),
            game,
        }
    }
}

pub(crate) struct Session {
    updates: watch::Sender<State>,
    game: Arc<RunningGame>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.updates.send_modify(|state| {
            state.games.retain(|game| !Arc::ptr_eq(game, &self.game));
        });
    }
}

#[derive(PartialEq)]
struct Activity {
    details: String,
    mode: Option<&'static str>,
    started_at: Option<u64>,
}

impl Activity {
    fn payload(&self) -> serde_json::Value {
        let mut payload = serde_json::json!({
            "type": 0,
            "details": self.details,
            "assets": { "large_image": "gmfn", "large_text": "GMFN Launcher" }
        });
        if let Some(start) = self.started_at {
            payload["timestamps"] = serde_json::json!({ "start": start });
        }
        if let Some(mode) = self.mode {
            payload["state"] = serde_json::json!(mode);
        }
        payload
    }
}

async fn run(mut updates: watch::Receiver<State>) {
    while updates.wait_for(|state| state.enabled).await.is_ok() {
        if let Ok(socket) = ipc::connect().await
            && publish(socket, &mut updates).await.is_ok()
        {
            continue;
        }
        tokio::select! {
            _ = time::sleep(Duration::from_secs(5)) => {}
            _ = updates.wait_for(|state| !state.enabled) => {}
        }
    }
}

async fn publish(
    socket: impl AsyncRead + AsyncWrite + Unpin,
    updates: &mut watch::Receiver<State>,
) -> Result<()> {
    let mut ipc = ipc::Connection::new(socket);
    ipc.handshake(APPLICATION_ID).await?;
    let mut last = None;
    let mut poll = time::interval(Duration::from_secs(1));
    poll.set_missed_tick_behavior(MissedTickBehavior::Skip);
    #[cfg(windows)]
    let mut window = minecraft_window::Observer::default();
    loop {
        let (enabled, game) = {
            let state = updates.borrow_and_update();
            (state.enabled, state.games.last().cloned())
        };
        if !enabled {
            return ipc.set_activity(None).await;
        }
        let activity = match &game {
            Some(game) => {
                #[cfg(windows)]
                let mode = window.details(game).await;
                #[cfg(not(windows))]
                let mode = None;
                let edition = match game.loader_kind {
                    Some(LoaderKind::Fabric) => "Fabric",
                    Some(LoaderKind::Forge) => "Forge",
                    Some(LoaderKind::Neoforge) => "NeoForge",
                    Some(LoaderKind::Quilt) => "Quilt",
                    None => "Minecraft",
                };
                Activity {
                    details: format!("{edition} {}", game.version_id),
                    mode,
                    started_at: Some(game.started_at),
                }
            }
            None => Activity {
                details: "На главном экране лаунчера".into(),
                mode: None,
                started_at: None,
            },
        };
        if updates.has_changed().unwrap_or(false) {
            continue;
        }
        if last.as_ref() != Some(&activity) {
            ipc.set_activity(Some(activity.payload())).await?;
            last = Some(activity);
        }

        tokio::select! {
            frame = ipc.next_frame() => { ipc.handle(frame?).await?; }
            _ = poll.tick(), if cfg!(windows) && game.is_some() => {}
            changed = updates.changed() => {
                if changed.is_err() {
                    return ipc.set_activity(None).await;
                }
            }
        }
    }
}
