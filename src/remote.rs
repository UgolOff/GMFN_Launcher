use anyhow::{Result, ensure};
use reqwest::blocking::{Client, RequestBuilder, Response};
use reqwest::{Url, redirect};
use serde::de::DeserializeOwned;
use std::io::Read;
use std::time::Duration;

// No redirects: neither OAuth credentials nor CurseForge's custom API-key header can be forwarded.
pub(crate) fn client() -> Result<Client> {
    Ok(Client::builder()
        .https_only(true)
        .redirect(redirect::Policy::none())
        .user_agent(concat!("GMFNLauncher/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(12))
        .timeout(Duration::from_secs(120))
        .build()?)
}

pub(crate) fn bytes(input: impl Read, max: u64) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    input.take(max + 1).read_to_end(&mut data)?;
    ensure!(
        data.len() as u64 <= max,
        "Ответ сервиса превышает допустимый размер"
    );
    Ok(data)
}

pub(crate) fn success(request: RequestBuilder) -> Result<Response> {
    let response = request.send()?.error_for_status()?;
    ensure!(
        response.status().is_success(),
        "Сервис вернул HTTP {}",
        response.status()
    );
    Ok(response)
}

pub(crate) fn json<T: DeserializeOwned>(request: RequestBuilder) -> Result<T> {
    Ok(serde_json::from_slice(&bytes(
        success(request)?,
        32 * 1024 * 1024,
    )?)?)
}

pub(crate) fn allowed_url(value: &str, hosts: &[&str]) -> Result<Url> {
    let url = Url::parse(value)?;
    ensure!(
        url.scheme() == "https"
            && hosts.contains(&url.host_str().unwrap_or_default())
            && url.username().is_empty()
            && url.password().is_none()
            && url.port().is_none(),
        "Сервис вернул неизвестный адрес загрузки"
    );
    Ok(url)
}

pub(crate) fn identifier(value: &str) -> Result<&str> {
    ensure!(
        !value.is_empty()
            && value.len() <= 180
            && value != "."
            && value != ".."
            && value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.+".contains(&b)),
        "Некорректный идентификатор"
    );
    Ok(value)
}
