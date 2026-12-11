use super::Tokens;
use crate::remote::bytes;
use anyhow::{Context, Result, bail, ensure};
use reqwest::blocking::Client;
use reqwest::header::{ACCEPT, RETRY_AFTER};
use serde_json::json;
use std::time::{Duration, Instant, SystemTime};

fn retry_after(value: &str) -> Option<Duration> {
    if let Ok(seconds) = value.parse() {
        return Some(Duration::from_secs(seconds));
    }
    let date = httpdate::parse_http_date(value).ok()?;
    Some(date.duration_since(SystemTime::now()).unwrap_or_default())
}

pub(super) fn login(
    client: &Client,
    base: &str,
    identity: &str,
    cancelled: &impl Fn() -> bool,
) -> Result<String> {
    let mut attempt = 1;
    loop {
        ensure!(!cancelled(), "Вход отменён");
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
        let response = client
            .post(format!("{base}{path}"))
            .header(ACCEPT, "application/json")
            .json(&body)
            .timeout(Duration::from_secs(20))
            .send()
            .context("Microsoft подтвердил вход, но не удалось связаться с Minecraft Services")?;
        ensure!(!cancelled(), "Вход отменён");
        let status = response.status().as_u16();
        match status {
            200..=299 => {
                let tokens: Tokens = serde_json::from_slice(&bytes(response, 128 * 1024)?)
                    .context("Minecraft Services вернул некорректный ответ на запрос входа")?;
                ensure!(
                    !tokens.access_token.is_empty(),
                    "Minecraft Services не вернул токен входа"
                );
                return Ok(tokens.access_token);
            }
            500 | 502 | 503 | 504 => (),
            401 => bail!(
                "Minecraft Services отклонил сессию Xbox (HTTP 401). Войдите через Microsoft ещё раз."
            ),
            403 => bail!(
                "Minecraft Services отказал в доступе (HTTP 403). Проверьте разрешения приложения и аккаунта."
            ),
            429 => bail!(
                "Minecraft Services временно ограничил число запросов на вход (HTTP 429). Повторите попытку позже."
            ),
            _ => bail!("Minecraft Services не принял запрос на вход (HTTP {status})."),
        }
        let delay = response
            .headers()
            .get(RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(retry_after)
            .unwrap_or(Duration::from_secs(attempt));
        ensure!(
            attempt < 3 && delay <= Duration::from_secs(15),
            "Microsoft подтвердил вход, но Minecraft Services временно недоступен (HTTP {status}). Повторите попытку позже."
        );
        drop(response);
        let deadline = Instant::now() + delay;
        while Instant::now() < deadline {
            ensure!(!cancelled(), "Вход отменён");
            std::thread::sleep(
                deadline
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(200)),
            );
        }
        attempt += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use tiny_http::{Header, Method, Response, Server};

    fn simulated_login(statuses: &[u16], retry_after: &str) -> Result<String> {
        const IDENTITY: &str = "XBL3.0 x=test-user;test-ticket";
        let server = Server::http((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
        let base = format!("http://{}", server.server_addr().to_ip().unwrap());
        let client = Client::builder().no_proxy().build().unwrap();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                for (index, &status) in statuses.iter().enumerate() {
                    let mut request = server
                        .recv_timeout(Duration::from_secs(5))
                        .unwrap()
                        .expect("expected login request");
                    assert_eq!(request.method(), &Method::Post);
                    let body: Value = serde_json::from_reader(request.as_reader()).unwrap();
                    if index == 0 {
                        assert_eq!(request.url(), "/launcher/login");
                        assert_eq!(body, json!({"xtoken": IDENTITY, "platform": "PC_LAUNCHER"}));
                    } else {
                        assert_eq!(request.url(), "/authentication/login_with_xbox");
                        assert_eq!(body, json!({"identityToken": IDENTITY}));
                    }
                    let body = if status == 200 {
                        r#"{"access_token":"test-minecraft-session"}"#
                    } else {
                        "<html>Service error</html>"
                    };
                    let response = Response::from_string(body)
                        .with_status_code(status)
                        .with_header(Header::from_bytes("Retry-After", retry_after).unwrap());
                    request.respond(response).unwrap();
                }
            });
            let deadline = Instant::now() + Duration::from_secs(5);
            login(&client, &base, IDENTITY, &|| Instant::now() >= deadline)
        })
    }

    #[test]
    fn launcher_503_uses_the_java_exchange_with_the_same_xbox_session() -> Result<()> {
        assert_eq!(simulated_login(&[503, 200], "0")?, "test-minecraft-session");
        Ok(())
    }

    #[test]
    fn permission_errors_and_rate_limits_do_not_try_another_route() {
        for status in [400, 401, 403, 429] {
            let error = simulated_login(&[status], "0").unwrap_err().to_string();
            assert!(error.contains(&format!("HTTP {status}")), "{error}");
        }
    }

    #[test]
    fn persistent_or_long_outage_is_reported_as_temporary() {
        let later = httpdate::fmt_http_date(SystemTime::now() + Duration::from_secs(600));
        for result in [
            simulated_login(&[503, 502, 503], "0"),
            simulated_login(&[503], &later),
        ] {
            let message = result.unwrap_err().to_string();
            assert!(
                message.contains("временно недоступен (HTTP 503)"),
                "{message}"
            );
        }
    }
}
