use crate::remote::bytes;
use anyhow::{Context, Result, bail, ensure};
use reqwest::StatusCode;
use reqwest::blocking::{Client, RequestBuilder, Response};
use reqwest::header::{ACCEPT, RETRY_AFTER};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::json;
use std::time::{Duration, Instant, SystemTime};

#[derive(Deserialize)]
pub(super) struct LoginToken {
    pub access_token: String,
    pub expires_in: Option<u64>,
}

fn retry_after(value: &str) -> Option<Duration> {
    let value = value.trim();
    if let Ok(seconds) = value.parse() {
        return Some(Duration::from_secs(seconds));
    }
    let date = httpdate::parse_http_date(value).ok()?;
    Some(date.duration_since(SystemTime::now()).unwrap_or_default())
}

fn retry_delay(response: &Response) -> Option<Duration> {
    response
        .headers()
        .get(RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(retry_after)
}

fn wait(delay: Duration, cancelled: &impl Fn() -> bool) -> Result<()> {
    let deadline = Instant::now() + delay;
    while Instant::now() < deadline {
        ensure!(!cancelled(), "Вход отменён");
        std::thread::sleep(
            deadline
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(200)),
        );
    }
    Ok(())
}

fn send(request: RequestBuilder, path: &str, cancelled: &impl Fn() -> bool) -> Result<Response> {
    let request = request.timeout(Duration::from_secs(20));
    let mut backoff = [10, 20, 40].into_iter();
    let mut remaining = Duration::from_secs(90);
    loop {
        ensure!(!cancelled(), "Вход отменён");
        let response = request
            .try_clone()
            .context("Не удалось повторить запрос Minecraft Services")?
            .send()
            .with_context(|| format!("Не удалось связаться с Minecraft Services ({path})"))?;
        ensure!(!cancelled(), "Вход отменён");
        if response.status() != StatusCode::TOO_MANY_REQUESTS {
            return Ok(response);
        }

        let next = backoff.next();
        let retry_after = retry_delay(&response);
        let delay = retry_after
            .unwrap_or_else(|| Duration::from_secs(next.unwrap_or_default()))
            .max(Duration::from_secs(1));
        if next.is_none() || delay > Duration::from_secs(60) || delay > remaining {
            let advice = if retry_after.is_some() {
                let seconds = delay
                    .as_secs()
                    .saturating_add(u64::from(delay.subsec_nanos() != 0));
                format!("Подождите {seconds} с и попробуйте снова.")
            } else {
                "Повторите попытку позже.".to_owned()
            };
            let reference = response
                .headers()
                .get("x-azure-ref")
                .and_then(|value| value.to_str().ok())
                .filter(|value| {
                    (1..=128).contains(&value.len())
                        && value
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                })
                .map(|value| format!(" Код запроса: {value}."))
                .unwrap_or_default();
            bail!("Minecraft Services ограничил запрос {path} (HTTP 429). {advice}{reference}");
        }

        // Repeat only this stage; restarting the Xbox flow adds requests to an already busy service.
        remaining -= delay;
        drop(response);
        wait(delay, cancelled)?;
    }
}

pub(super) fn response_json<T: DeserializeOwned>(
    request: RequestBuilder,
    path: &str,
    cancelled: &impl Fn() -> bool,
) -> Result<T> {
    let response = send(request, path, cancelled)?.error_for_status()?;
    ensure!(
        response.status().is_success(),
        "Minecraft Services вернул HTTP {}",
        response.status()
    );
    Ok(serde_json::from_slice(&bytes(response, 32 * 1024 * 1024)?)?)
}

pub(super) fn login(
    client: &Client,
    base: &str,
    identity: &str,
    cancelled: &impl Fn() -> bool,
) -> Result<LoginToken> {
    let mut attempt = 1;
    loop {
        let (path, body) = if attempt == 1 {
            (
                "/launcher/login",
                json!({"xtoken": identity, "platform": "PC_LAUNCHER"}),
            )
        } else {
            (
                "/authentication/login_with_xbox",
                json!({"identityToken": identity}),
            )
        };
        let request = client
            .post(format!("{base}{path}"))
            .header(ACCEPT, "application/json")
            .json(&body);
        let response = send(request, path, cancelled)?;
        let status = response.status().as_u16();
        let delay = match status {
            200..=299 => {
                let tokens: LoginToken = serde_json::from_slice(&bytes(response, 128 * 1024)?)
                    .context("Minecraft Services вернул некорректный ответ на запрос входа")?;
                ensure!(
                    !tokens.access_token.is_empty(),
                    "Minecraft Services не вернул токен входа"
                );
                return Ok(tokens);
            }
            500 | 502 | 503 | 504 => {
                let delay = retry_delay(&response).unwrap_or(Duration::from_secs(attempt));
                ensure!(
                    attempt < 3 && delay <= Duration::from_secs(15),
                    "Microsoft подтвердил вход, но Minecraft Services временно недоступен (HTTP {status}). Повторите попытку позже."
                );
                attempt += 1;
                delay
            }
            401 => bail!(
                "Minecraft Services отклонил сессию Xbox (HTTP 401). Войдите через Microsoft ещё раз."
            ),
            403 => bail!(
                "Minecraft Services отказал в доступе (HTTP 403). Проверьте разрешения приложения и аккаунта."
            ),
            _ => bail!("Minecraft Services не принял запрос на вход (HTTP {status})."),
        };
        drop(response);
        wait(delay, cancelled)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use tiny_http::{Header, Method, Server};

    const LAUNCHER: &str = "/launcher/login";
    const JAVA: &str = "/authentication/login_with_xbox";

    fn simulated_login(steps: &[(&str, u16)], retry_after: &str) -> Result<String> {
        const IDENTITY: &str = "XBL3.0 x=test-user;test-ticket";
        let server = Server::http((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
        let base = format!("http://{}", server.server_addr().to_ip().unwrap());
        let client = Client::builder().no_proxy().build().unwrap();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                for &(path, status) in steps {
                    let mut request = server
                        .recv_timeout(Duration::from_secs(5))
                        .unwrap()
                        .expect("expected login request");
                    assert_eq!(request.method(), &Method::Post);
                    assert_eq!(request.url(), path);
                    let body: Value = serde_json::from_reader(request.as_reader()).unwrap();
                    if path == LAUNCHER {
                        assert_eq!(body, json!({"xtoken": IDENTITY, "platform": "PC_LAUNCHER"}));
                    } else {
                        assert_eq!(body, json!({"identityToken": IDENTITY}));
                    }
                    let body = if status == 200 {
                        r#"{"access_token":"test-minecraft-session"}"#
                    } else {
                        "<html>Service error</html>"
                    };
                    let response = tiny_http::Response::from_string(body)
                        .with_status_code(status)
                        .with_header(Header::from_bytes("Retry-After", retry_after).unwrap())
                        .with_header(Header::from_bytes("X-Azure-Ref", "test-request-id").unwrap());
                    request.respond(response).unwrap();
                }
            });
            let deadline = Instant::now() + Duration::from_secs(5);
            login(&client, &base, IDENTITY, &|| Instant::now() >= deadline).map(|t| t.access_token)
        })
    }

    #[test]
    fn launcher_503_uses_the_java_exchange_with_the_same_xbox_session() -> Result<()> {
        assert_eq!(
            simulated_login(&[(LAUNCHER, 503), (JAVA, 200)], "0")?,
            "test-minecraft-session"
        );
        Ok(())
    }

    #[test]
    fn permission_errors_do_not_try_another_route() {
        for status in [400, 401, 403] {
            let error = simulated_login(&[(LAUNCHER, status)], "0")
                .unwrap_err()
                .to_string();
            assert!(error.contains(&format!("HTTP {status}")), "{error}");
        }
    }

    #[test]
    fn a_short_rate_limit_waits_and_retries_the_same_request() -> Result<()> {
        let start = Instant::now();
        assert_eq!(
            simulated_login(&[(LAUNCHER, 429), (LAUNCHER, 429), (LAUNCHER, 200)], "1")?,
            "test-minecraft-session"
        );
        assert!(start.elapsed() >= Duration::from_secs(2));
        Ok(())
    }

    #[test]
    fn lookup_retries_a_rate_limit_with_the_same_minecraft_token() -> Result<()> {
        let server = Server::http((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
        let path = "/minecraft/profile";
        let url = format!("http://{}{path}", server.server_addr().to_ip().unwrap());
        let client = Client::builder().no_proxy().build()?;
        std::thread::scope(|scope| -> Result<()> {
            scope.spawn(move || {
                for status in [429, 200] {
                    let request = server
                        .recv_timeout(Duration::from_secs(5))
                        .unwrap()
                        .unwrap();
                    assert_eq!(request.method(), &Method::Get);
                    assert_eq!(request.url(), path);
                    assert!(request.headers().iter().any(|header| {
                        header.field.equiv("Authorization")
                            && header.value.as_str() == "Bearer test-token"
                    }));
                    let response = tiny_http::Response::from_string(r#"{"name":"Steve"}"#)
                        .with_status_code(status)
                        .with_header(Header::from_bytes("Retry-After", "1").unwrap());
                    request.respond(response).unwrap();
                }
            });
            let profile: Value =
                response_json(client.get(url).bearer_auth("test-token"), path, &|| false)?;
            assert_eq!(profile["name"], "Steve");
            Ok(())
        })
    }

    #[test]
    fn a_long_or_repeated_rate_limit_is_reported_without_another_request() {
        let long = simulated_login(&[(LAUNCHER, 429)], "120")
            .unwrap_err()
            .to_string();
        assert!(long.contains("Подождите 120 с"), "{long}");
        assert!(long.contains("test-request-id"), "{long}");
        let repeated = simulated_login(&[(LAUNCHER, 429); 4], "0")
            .unwrap_err()
            .to_string();
        assert!(repeated.contains("HTTP 429"), "{repeated}");
        assert!(repeated.contains(LAUNCHER), "{repeated}");
    }

    #[test]
    fn persistent_or_long_outage_is_reported_as_temporary() {
        let later = httpdate::fmt_http_date(SystemTime::now() + Duration::from_secs(600));
        for result in [
            simulated_login(&[(LAUNCHER, 503), (JAVA, 502), (JAVA, 503)], "0"),
            simulated_login(&[(LAUNCHER, 503)], &later),
        ] {
            let message = result.unwrap_err().to_string();
            assert!(
                message.contains("временно недоступен (HTTP 503)"),
                "{message}"
            );
        }
    }
}
