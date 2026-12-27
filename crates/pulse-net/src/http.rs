//! The shared HTTP client (the original's `__pulseFetch`).
use std::time::Duration;

use serde_json::Value;

pub const DESKTOP_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0 Safari/537.36";

/// HTTP client plus the per-service state the original keeps in module variables.
pub struct Net {
    pub client: reqwest::Client,
    pub youtube: tokio::sync::Mutex<crate::youtube::State>,
    pub soundcloud: tokio::sync::Mutex<Option<String>>,
}

impl Net {
    pub fn new() -> crate::Result<Self> {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(60))
            .gzip(true)
            .build()?;
        Ok(Self {
            client,
            youtube: Default::default(),
            soundcloud: Default::default(),
        })
    }

    pub async fn text(&self, url: &str, ua: &str) -> crate::Result<String> {
        Ok(self
            .client
            .get(url)
            .header("User-Agent", ua)
            .send()
            .await?
            .text()
            .await?)
    }

    /// The status and JSON a service answers `req` with. A reply that isn't JSON (a block page, a
    /// body cut off or mangled on the way) is asked for once more, uncompressed; after that the
    /// error says which service it was and what came back.
    pub async fn json(&self, service: &str, req: reqwest::RequestBuilder) -> crate::Result<(u16, Value)> {
        let again = req.try_clone().map(|r| r.header("Accept-Encoding", "identity"));
        match read_json(service, req).await {
            Err(crate::Error::Msg(first)) => match again {
                Some(r) => {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    read_json(service, r).await
                }
                None => Err(first.into()),
            },
            done => done,
        }
    }
}

async fn read_json(service: &str, req: reqwest::RequestBuilder) -> crate::Result<(u16, Value)> {
    let r = req.send().await?;
    let status = r.status().as_u16();
    let kind = r.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("no type").to_string();
    let body = r.bytes().await.map_err(|e| {
        let why = std::error::Error::source(&e).map_or_else(|| e.to_string(), |s| s.to_string());
        format!("{service}'s answer was cut off ({status}, {why})")
    })?;
    match serde_json::from_slice(&body) {
        Ok(v) => Ok((status, v)),
        // the caller decides what a refusal means (SoundCloud's 401 has an empty body)
        Err(_) if status == 401 || status == 403 => Ok((status, Value::Null)),
        Err(_) if status == 429 => Err(format!("{service} is limiting requests from your connection (429), try again later").into()),
        Err(_) => Err(format!("{service} sent something unreadable ({status}, {kind}, {} bytes)", body.len()).into()),
    }
}
