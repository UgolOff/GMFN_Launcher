use super::{LOGIN, SCOPE};
use anyhow::{Context, Result, anyhow, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};
use tiny_http::{Header, Method, Request, Response, Server};

#[derive(Serialize)]
pub(super) struct CodeGrant<'a> {
    grant_type: &'static str,
    client_id: &'a str,
    redirect_uri: String,
    code: String,
    code_verifier: String,
}

#[derive(Deserialize)]
struct Callback {
    state: String,
    code: Option<String>,
    error: Option<String>,
}

fn random_secret() -> Result<String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn callback(request: &Request, host: &str, state: &str) -> Option<Result<String>> {
    if request.method() != &Method::Get
        || !request
            .headers()
            .iter()
            .any(|h| h.field.equiv("Host") && h.value.as_str() == host)
    {
        return None;
    }
    let query = request.url().strip_prefix("/?")?;
    let reply: Callback = serde_urlencoded::from_str(query).ok()?;
    if reply.state != state {
        return None;
    }
    Some(match (reply.code, reply.error.as_deref()) {
        (Some(code), None) if !code.is_empty() => Ok(code),
        (None, Some("access_denied")) => Err(anyhow!("Вход отменён в браузере")),
        _ => Err(anyhow!("Microsoft не подтвердил вход. Начните вход заново")),
    })
}

pub(super) fn authorize<'a>(
    client_id: &'a str,
    open_browser: impl FnOnce(&str) -> Result<()>,
    cancelled: &impl Fn() -> bool,
) -> Result<CodeGrant<'a>> {
    let server = Server::http((std::net::Ipv4Addr::LOCALHOST, 0))
        .map_err(anyhow::Error::from_boxed)
        .context("Не удалось открыть локальный порт для входа. Выберите «Войти по коду»")?;
    let port = server
        .server_addr()
        .to_ip()
        .context("Не найден локальный порт")?
        .port();
    let host = format!("localhost:{port}");
    let redirect_uri = format!("http://{host}/");
    let state = random_secret()?;
    let code_verifier = random_secret()?;
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(code_verifier.as_bytes()));
    let mut url = Url::parse(&format!("{LOGIN}/authorize"))?;
    url.query_pairs_mut().extend_pairs([
        ("client_id", client_id),
        ("redirect_uri", &redirect_uri),
        ("response_type", "code"),
        ("scope", SCOPE),
        ("prompt", "select_account"),
        ("state", &state),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
    ]);
    ensure!(!cancelled(), "Вход отменён");
    open_browser(url.as_str())?;

    let deadline = Instant::now() + Duration::from_secs(600);
    loop {
        ensure!(!cancelled(), "Вход отменён");
        ensure!(
            Instant::now() < deadline,
            "Время ожидания Microsoft истекло. Начните вход заново"
        );
        let Some(request) = server.recv_timeout(Duration::from_millis(200))? else {
            continue;
        };
        let result = callback(&request, &host, &state);
        let (status, message) = if result.is_some() {
            (
                200,
                "Ответ получен. Можно закрыть эту вкладку и вернуться в GMFN Launcher.",
            )
        } else {
            (
                400,
                "Этот запрос не относится к текущему входу в GMFN Launcher.",
            )
        };
        let response = Response::from_string(message)
            .with_status_code(status)
            .with_header("Cache-Control: no-store".parse::<Header>().unwrap())
            .with_header("Referrer-Policy: no-referrer".parse::<Header>().unwrap());
        let _ = request.respond(response);
        if let Some(code) = result {
            return Ok(CodeGrant {
                grant_type: "authorization_code",
                client_id,
                redirect_uri,
                code: code?,
                code_verifier,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::blocking::Client;
    use std::{collections::HashMap, sync::mpsc, thread};

    #[test]
    fn loopback_accepts_only_this_attempt_and_binds_the_code_to_its_verifier() -> Result<()> {
        let (tx, rx) = mpsc::channel();
        let deadline = Instant::now() + Duration::from_secs(10);
        let login = thread::spawn(move || {
            authorize("gmfn", |url| Ok(tx.send(url.to_owned())?), &|| {
                Instant::now() >= deadline
            })
        });
        let url = Url::parse(&rx.recv_timeout(Duration::from_secs(5))?)?;
        let params: HashMap<_, _> = url.query_pairs().collect();
        assert_eq!(
            url.as_str().split('?').next(),
            Some("https://login.microsoftonline.com/consumers/oauth2/v2.0/authorize")
        );
        assert_eq!(params["code_challenge_method"], "S256");
        assert!(!params.contains_key("code_verifier"));
        let redirect = params["redirect_uri"].as_ref();
        let client = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(3))
            .build()?;
        for query in [
            "state=stale&code=ignore".into(),
            format!(
                "state={}&state={}&code=ignore",
                params["state"], params["state"]
            ),
        ] {
            assert_eq!(
                client.get(format!("{redirect}?{query}")).send()?.status(),
                400
            );
        }
        let response = client
            .get(redirect)
            .query(&[("state", params["state"].as_ref()), ("code", "opaque+/=")])
            .send()?;
        assert_eq!(response.status(), 200);
        let grant = login.join().unwrap()?;
        assert_eq!(grant.code, "opaque+/=");
        assert_eq!(grant.redirect_uri, redirect);
        assert_eq!(
            params["code_challenge"],
            URL_SAFE_NO_PAD.encode(Sha256::digest(grant.code_verifier.as_bytes()))
        );
        Ok(())
    }
}
