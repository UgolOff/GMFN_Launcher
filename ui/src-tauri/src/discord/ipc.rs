use anyhow::{Context, Result, bail, ensure};
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::io;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::time::timeout;
use tokio_util::codec::{FramedRead, LengthDelimitedCodec};
use uuid::Uuid;

const HANDSHAKE: u32 = 0;
const MESSAGE: u32 = 1;
const CLOSE: u32 = 2;
const PING: u32 = 3;
const PONG: u32 = 4;
const IO_TIMEOUT: Duration = Duration::from_secs(3);

pub(super) struct Connection<S>(FramedRead<S, LengthDelimitedCodec>);

impl<S: AsyncRead + AsyncWrite + Unpin> Connection<S> {
    pub(super) fn new(socket: S) -> Self {
        let frames = LengthDelimitedCodec::builder()
            .little_endian()
            .length_field_offset(4)
            .length_field_type::<u32>()
            .length_adjustment(8)
            .num_skip(0)
            .max_frame_length(64 * 1024)
            .new_read(socket);
        Self(frames)
    }

    pub(super) async fn handshake(&mut self, client_id: &str) -> Result<()> {
        let hello = json!({ "v": 1, "client_id": client_id });
        self.send(HANDSHAKE, &serde_json::to_vec(&hello)?).await?;
        let ready = timeout(IO_TIMEOUT, self.response(None)).await??;
        ensure!(ready["evt"] == "READY", "Discord не принял подключение RPC");
        Ok(())
    }

    pub(super) async fn set_activity(&mut self, activity: Option<Value>) -> Result<()> {
        let nonce = Uuid::new_v4().to_string();
        let update = json!({
            "cmd": "SET_ACTIVITY",
            "args": { "pid": std::process::id(), "activity": activity },
            "nonce": nonce,
        });
        self.send(MESSAGE, &serde_json::to_vec(&update)?).await?;
        let reply = timeout(IO_TIMEOUT, self.response(Some(&nonce))).await??;
        ensure!(reply["evt"] != "ERROR", "Discord отклонил статус RPC");
        Ok(())
    }

    async fn response(&mut self, nonce: Option<&str>) -> Result<Value> {
        loop {
            let frame = self.next_frame().await?;
            if let Some(reply) = self.handle(frame).await?
                && (nonce.is_none() || reply["nonce"].as_str() == nonce)
            {
                return Ok(reply);
            }
        }
    }

    pub(super) async fn next_frame(&mut self) -> Result<(u32, Vec<u8>)> {
        let frame = self
            .0
            .next()
            .await
            .context("Discord закрыл соединение RPC")??;
        let opcode = u32::from_le_bytes(frame[..4].try_into().unwrap());
        Ok((opcode, frame[8..].to_vec()))
    }

    pub(super) async fn handle(&mut self, (opcode, body): (u32, Vec<u8>)) -> Result<Option<Value>> {
        match opcode {
            MESSAGE => return Ok(Some(serde_json::from_slice(&body)?)),
            CLOSE => bail!("Discord закрыл соединение RPC"),
            PING => self.send(PONG, &body).await?,
            _ => (),
        }
        Ok(None)
    }

    async fn send(&mut self, opcode: u32, body: &[u8]) -> Result<()> {
        let mut frame = Vec::with_capacity(8 + body.len());
        frame.extend_from_slice(&opcode.to_le_bytes());
        frame.extend_from_slice(&(body.len() as u32).to_le_bytes());
        frame.extend_from_slice(body);
        timeout(IO_TIMEOUT, self.0.get_mut().write_all(&frame)).await??;
        Ok(())
    }
}

#[cfg(windows)]
pub(super) async fn connect() -> io::Result<impl AsyncRead + AsyncWrite + Unpin> {
    use tokio::net::windows::named_pipe::ClientOptions;

    for number in 0..10 {
        if let Ok(pipe) = ClientOptions::new().open(format!(r"\\.\pipe\discord-ipc-{number}")) {
            return Ok(pipe);
        }
    }
    Err(io::ErrorKind::NotFound.into())
}

#[cfg(unix)]
pub(super) async fn connect() -> io::Result<impl AsyncRead + AsyncWrite + Unpin> {
    use std::path::PathBuf;
    use tokio::net::UnixStream;

    let directories = ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .chain([PathBuf::from("/tmp")]);
    for directory in directories {
        for dir in [&directory, &directory.join("app/com.discordapp.Discord")] {
            for number in 0..10 {
                if let Ok(socket) =
                    UnixStream::connect(dir.join(format!("discord-ipc-{number}"))).await
                {
                    return Ok(socket);
                }
            }
        }
    }
    Err(io::ErrorKind::NotFound.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discord::{APPLICATION_ID, State, publish};
    use tokio::sync::watch;

    #[tokio::test]
    async fn activity_is_published_and_cleared_when_disabled() -> Result<()> {
        let (launcher, discord) = tokio::io::duplex(4096);
        let (updates, mut receiver) = watch::channel(State {
            enabled: true,
            games: vec![],
        });
        let mock = async {
            let mut peer = Connection::new(discord);
            let (opcode, body) = peer.next_frame().await?;
            assert_eq!(opcode, HANDSHAKE);
            assert_eq!(
                serde_json::from_slice::<Value>(&body)?,
                json!({ "v": 1, "client_id": APPLICATION_ID })
            );
            peer.send(PING, b"{}").await?;
            assert_eq!(peer.next_frame().await?, (PONG, b"{}".to_vec()));
            peer.send(MESSAGE, br#"{"cmd":"DISPATCH","evt":"READY"}"#)
                .await?;

            for enabled in [true, false] {
                let (opcode, body) = peer.next_frame().await?;
                assert_eq!(opcode, MESSAGE);
                let update: Value = serde_json::from_slice(&body)?;
                assert_eq!(update["cmd"], "SET_ACTIVITY");
                let activity = &update["args"]["activity"];
                if enabled {
                    assert_eq!(activity["details"], "На главном экране лаунчера");
                    assert_eq!(activity["assets"]["large_image"], "gmfn");
                } else {
                    assert!(activity.is_null());
                }
                let reply = json!({ "cmd": "SET_ACTIVITY", "nonce": update["nonce"] });
                peer.send(MESSAGE, &serde_json::to_vec(&reply)?).await?;
                if enabled {
                    updates.send_modify(|state| state.enabled = false);
                }
            }
            Ok::<_, anyhow::Error>(())
        };
        timeout(Duration::from_secs(5), async {
            tokio::try_join!(publish(launcher, &mut receiver), mock)
        })
        .await??;
        Ok(())
    }
}
