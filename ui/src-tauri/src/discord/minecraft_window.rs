use gmfn_launcher::launch::RunningGame;
use serde::Deserialize;
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::sync::Arc;
use windows_sys::Win32::Foundation::{HWND, LPARAM};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
};
use windows_sys::core::BOOL;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum World {
    Singleplayer,
    Server,
}

#[derive(Default)]
pub(super) struct Observer {
    last: Option<(u32, String, Option<World>)>,
}

impl Observer {
    pub(super) async fn details(&mut self, game: &Arc<RunningGame>) -> Option<&'static str> {
        let title = window_title(game.pid);
        if self
            .last
            .as_ref()
            .is_none_or(|(pid, previous, _)| *pid != game.pid || *previous != title)
        {
            // Minecraft appends the translated mode after joining a world and removes it on exit.
            let world = match title.rsplit_once(" - ").map(|(_, label)| label) {
                Some("Singleplayer") => Some(World::Singleplayer),
                Some(
                    "Multiplayer (3rd-party)"
                    | "Multiplayer (3rd-party Server)"
                    | "Multiplayer (Third-party Server)"
                    | "Multiplayer (LAN)"
                    | "Multiplayer (Realms)",
                ) => Some(World::Server),
                Some(label) => {
                    let game = game.clone();
                    let label = label.to_owned();
                    tauri::async_runtime::spawn_blocking(move || localized_world(&game, &label))
                        .await
                        .ok()
                        .flatten()
                }
                // shortcut: use the version when Minecraft does not report a mode in its title.
                None => None,
            };
            self.last = Some((game.pid, title, world));
        }
        match self.last.as_ref()?.2? {
            World::Singleplayer => Some("Играет в одиночном мире"),
            World::Server => Some("Играет на сервере"),
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Titles {
    #[serde(rename = "title.singleplayer")]
    singleplayer: String,
    #[serde(rename = "title.multiplayer.other")]
    server: String,
    #[serde(rename = "title.multiplayer.realms")]
    realms: String,
    #[serde(rename = "title.multiplayer.lan")]
    lan: String,
}

impl Titles {
    fn world(&self, label: &str) -> Option<World> {
        if label.is_empty() {
            return None;
        }
        if label == self.singleplayer {
            return Some(World::Singleplayer);
        }
        [&self.server, &self.realms, &self.lan]
            .into_iter()
            .any(|title| title == label)
            .then_some(World::Server)
    }
}

fn localized_world(game: &RunningGame, label: &str) -> Option<World> {
    let options = File::open(game.game_dir.join("options.txt")).ok()?;
    let language = BufReader::new(options.take(128 * 1024))
        .lines()
        .map_while(Result::ok)
        .find_map(|line| line.strip_prefix("lang:").map(str::to_owned))?;
    let asset = game.open_language_asset(language.trim()).ok()??;
    let titles: Titles = serde_json::from_reader(BufReader::new(asset)).ok()?;
    titles.world(label)
}

fn window_title(pid: u32) -> String {
    let mut search = (pid, String::new());
    // EnumWindows calls the callback synchronously with this live, exclusive reference.
    unsafe { EnumWindows(Some(find_window), std::ptr::from_mut(&mut search) as LPARAM) };
    search.1
}

unsafe extern "system" fn find_window(window: HWND, context: LPARAM) -> BOOL {
    // SAFETY: window_title supplies a valid pointer to this tuple for the enumeration.
    let (pid, found) = unsafe { &mut *(context as *mut (u32, String)) };
    let mut owner = 0;
    unsafe { GetWindowThreadProcessId(window, &mut owner) };
    if owner != *pid || unsafe { IsWindowVisible(window) } == 0 {
        return 1;
    }

    let mut buffer = [0; 512];
    let count = unsafe { GetWindowTextW(window, buffer.as_mut_ptr(), buffer.len() as i32) };
    let title = String::from_utf16_lossy(&buffer[..count as usize]);
    if title.starts_with("Minecraft") {
        *found = title;
        return 0;
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_localized_world_modes() -> serde_json::Result<()> {
        let titles: Titles = serde_json::from_value(serde_json::json!({
            "title.singleplayer": "Одиночная игра",
            "title.multiplayer.lan": "Сетевая игра (локальная)",
            "title.multiplayer.realms": "Сетевая игра (Realms)",
            "title.multiplayer.other": "Сетевая игра (сторонний сервер)",
        }))?;
        assert_eq!(titles.world("Одиночная игра"), Some(World::Singleplayer));
        for label in [
            "Сетевая игра (локальная)",
            "Сетевая игра (Realms)",
            "Сетевая игра (сторонний сервер)",
        ] {
            assert_eq!(titles.world(label), Some(World::Server));
        }
        assert_eq!(titles.world("Сетевая игра"), None);
        assert_eq!(titles.world(""), None);
        Ok(())
    }
}
