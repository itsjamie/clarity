//! GIFs from a provider outside, for people in a group. Their apps ask this
//! server, and only this server asks the provider. So the provider learns the
//! words of a search, but never who looks for them. Nothing is stored, and
//! neither words nor names go to the log.

mod cache;
mod fetch;

use crate::{
    AppState,
    app::{AppError, Reported, validate_origin},
    client_ip::client_ip,
    rate_limit::SessionRateLimiter,
};
use anyhow::Context;
use axum::{
    Extension, Json, Router,
    body::Bytes,
    extract::{
        ConnectInfo, DefaultBodyLimit, Path, Query, State,
        rejection::{BytesRejection, PathRejection, QueryRejection},
    },
    http::{HeaderMap, StatusCode, header},
    middleware::map_response,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use cache::{Answer, Cache};
use clarity_core::SharedPass;
use clarity_protocol::{
    ErrorCode, GIF_MEDIA_URL, Gif, GifPage, GifSearch, MAX_GIF_QUERY_CHARS, MAX_GIF_SIDE, gif_stem,
    profile::visible_line,
};
use fetch::{Content, Failure, Fetcher, Limits};
use serde::Deserialize;
use std::{
    ffi::OsStr,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::Duration,
};
use url::form_urlencoded::byte_serialize;

const SEARCHES_PER_MINUTE: u32 = 60;
const PICTURES_PER_MINUTE: u32 = 900;
/// GIFs also count in whole megabytes. A still is too small to be one.
const MEGABYTES_PER_MINUTE: u32 = 1024;
const MEGABYTE: u32 = 1024 * 1024;
/// Enough for the longest query with every character escaped.
const MAX_SEARCH_BYTES: usize = 2048;
const LAST_PAGE: u32 = 40;
const GIFS_PER_PAGE: usize = 24;
const MAX_TITLE_CHARS: usize = 100;

/// Many times what the provider needs for one page.
const MAX_PAGE_BYTES: u32 = 256 * 1024;
const MAX_FILE_BYTES: u32 = 8 * MEGABYTE;
const MAX_STILL_BYTES: u32 = 128 * 1024;

const CACHED_PAGES: usize = 256;
const KEEP_PAGE: Duration = Duration::from_secs(5 * 60);
const CACHED_PICTURE_BYTES: usize = 64 * 1024 * 1024;
/// As long as browsers keep one. A name always means the same picture.
const KEEP_PICTURE: Duration = Duration::from_secs(24 * 60 * 60);
/// What the cache needs for an entry besides the picture.
const ENTRY_BYTES: usize = 1024;

/// Where GIFs come from.
#[derive(Debug, PartialEq, Eq)]
struct Provider {
    api: String,
    media: String,
}

/// Reads GROUPS_GIFS. `None` turns GIFs off.
fn provider(setting: &OsStr) -> anyhow::Result<Option<Provider>> {
    let (api, media) = match setting.to_str() {
        Some("" | "on") => ("https://gifsnap.com".to_owned(), GIF_MEDIA_URL.to_owned()),
        Some("off") => return Ok(None),
        // A stand-in for tests, so only on this computer.
        setting => {
            let address = setting
                .and_then(|setting| setting.strip_prefix("http://"))
                .and_then(|address| address.parse::<SocketAddrV4>().ok())
                .filter(|address| *address.ip() == Ipv4Addr::LOCALHOST && address.port() != 0)
                .context("GROUPS_GIFS must be on, off or http://127.0.0.1:<port>")?;
            (
                format!("http://{address}"),
                format!("http://{address}/media"),
            )
        }
    };
    Ok(Some(Provider { api, media }))
}

#[derive(Clone)]
pub(crate) struct Gifs(Arc<Service>);

struct Service {
    provider: Provider,
    pass: SharedPass,
    fetcher: Fetcher,
    pages: Cache<GifPage>,
    pictures: Cache<Picture>,
    errors: AtomicU64,
    warnings: Mutex<SessionRateLimiter>,
}

impl Gifs {
    /// `setting` is GROUPS_GIFS. `None` when it turns GIFs off.
    pub fn new(setting: &OsStr) -> anyhow::Result<Option<Self>> {
        let Some(provider) = provider(setting)? else {
            return Ok(None);
        };
        let picture_bytes = |answer: &Answer<Picture>| {
            ENTRY_BYTES + answer.as_ref().map_or(0, |picture| picture.bytes.len())
        };
        Ok(Some(Self(Arc::new(Service {
            provider,
            pass: SharedPass::random(),
            fetcher: Fetcher::new(&Limits::default()),
            pages: Cache::new(CACHED_PAGES, |_| 1, KEEP_PAGE),
            pictures: Cache::new(CACHED_PICTURE_BYTES, picture_bytes, KEEP_PICTURE),
            errors: AtomicU64::new(0),
            warnings: Mutex::new(SessionRateLimiter::per_minute(1)),
        }))))
    }

    /// Goes to every member of a group, and changes when the server restarts.
    pub fn pass(&self) -> &str {
        self.0.pass.as_str()
    }

    /// Requests to the provider, errors, and bytes in the cache.
    pub fn metrics(&self) -> [u64; 3] {
        [
            self.0.fetcher.requests(),
            self.0.errors.load(Relaxed),
            self.0.pictures.size() as u64,
        ]
    }

    async fn page(&self, query: &str, page: u32) -> Answer<GifPage> {
        let range = format!("page={page}&limit={GIFS_PER_PAGE}");
        let path = if query.is_empty() {
            format!("trending?{range}")
        } else {
            let words: String = byte_serialize(query.as_bytes()).collect();
            format!("search?q={words}&{range}")
        };
        // It can refuse words, and then it has nothing for them. All the rest
        // is an outage, even 404: the address of every search is gone.
        let refused = (!query.is_empty()).then_some(StatusCode::BAD_REQUEST);
        let gifs = self.clone();
        let address = format!("{}/api/v1/gifs/{path}", self.0.provider.api);
        let request = async move {
            let (content, took) = gifs.0.fetcher.get(&address, MAX_PAGE_BYTES, refused).await;
            let found = match content {
                Ok(content) => read_page(content.as_ref(), page),
                Err(Failure::Missing) => Ok(GifPage {
                    gifs: vec![],
                    next: None,
                }),
                Err(Failure::TooLarge) => Err(Failure::Unavailable),
                Err(failure) => Err(failure),
            };
            (gifs.report(found), took)
        };
        self.0.pages.get(path, request).await
    }

    async fn picture(&self, path: String, most: u32) -> Answer<Picture> {
        let gifs = self.clone();
        let address = format!("{}/{path}", self.0.provider.media);
        let request = async move {
            let missing = Some(StatusCode::NOT_FOUND);
            let (content, took) = gifs.0.fetcher.get(&address, most, missing).await;
            (gifs.report(content.and_then(Picture::read)), took)
        };
        self.0.pictures.get(path, request).await
    }

    /// Tells the operator what went wrong, without a word about what for.
    fn report<T>(&self, answer: Answer<T>) -> Answer<T> {
        if let Err(failure @ (Failure::Busy | Failure::Unavailable)) = &answer {
            self.0.errors.fetch_add(1, Relaxed);
            let mut warnings = self.0.warnings.lock().expect("GIF warnings");
            if *failure == Failure::Unavailable && warnings.check() {
                tracing::warn!("The GIF provider cannot be reached or sends nothing usable");
            }
        }
        answer
    }

    fn admit(&self, shown: &str) -> Result<(), AppError> {
        if self.0.pass.admits(shown) {
            return Ok(());
        }
        Err(AppError::new(
            StatusCode::FORBIDDEN,
            ErrorCode::AuthorizationDenied,
            "The GIF pass is wrong or out of date.",
        ))
    }
}

/// The results that can be passed on.
fn read_page(answer: &[u8], page: u32) -> Answer<GifPage> {
    #[derive(Deserialize)]
    struct Found {
        data: Vec<serde_json::Value>,
        pagination: Pagination,
    }
    #[derive(Deserialize)]
    struct Pagination {
        has_next: bool,
    }
    let found: Found = serde_json::from_slice(answer).map_err(|_| Failure::Unavailable)?;
    let gifs = found.data.into_iter().filter_map(read_gif);
    Ok(GifPage {
        gifs: gifs.take(GIFS_PER_PAGE).collect(),
        next: (found.pagination.has_next && page < LAST_PAGE).then_some(page + 1),
    })
}

fn read_gif(found: serde_json::Value) -> Option<Gif> {
    #[derive(Deserialize)]
    struct Found {
        title: Option<String>,
        url: String,
        preview_url: Option<String>,
        width: u16,
        height: u16,
    }
    let found: Found = serde_json::from_value(found).ok()?;
    let name = found.url.strip_prefix(GIF_MEDIA_URL)?;
    let name = name.strip_prefix("/gifs/")?;
    let still = format!("{GIF_MEDIA_URL}/{}", still_path(name)?);
    let title = visible_line(&found.title.unwrap_or_default());
    let sides = 1..=MAX_GIF_SIDE;
    (sides.contains(&found.width) && sides.contains(&found.height)).then(|| Gif {
        name: name.to_owned(),
        title: title.chars().take(MAX_TITLE_CHARS).collect(),
        width: found.width,
        height: found.height,
        still: found.preview_url == Some(still),
    })
}

/// Where the provider keeps the still of a GIF. `None` for a bad name.
fn still_path(name: &str) -> Option<String> {
    gif_stem(name).map(|stem| format!("thumbnails/{stem}.webp"))
}

#[derive(Clone)]
struct Picture {
    kind: &'static str,
    bytes: Bytes,
}

impl Picture {
    fn read(content: Content) -> Answer<Self> {
        Ok(Self {
            kind: kind(content.as_ref()).ok_or(Failure::Unavailable)?,
            bytes: Bytes::from_owner(content),
        })
    }
}

/// Looks at the content itself, whatever the provider calls it.
fn kind(content: &[u8]) -> Option<&'static str> {
    match image::guess_format(content).ok()? {
        image::ImageFormat::Gif => Some("image/gif"),
        // It says how long it is. A browser accepts one that was cut off, and draws nothing.
        image::ImageFormat::WebP => {
            let length = u32::from_le_bytes(*content[4..].first_chunk()?);
            (content.len() - 8 >= length as usize).then_some("image/webp")
        }
        _ => None,
    }
}

impl IntoResponse for Picture {
    fn into_response(self) -> Response {
        let headers = [
            (header::CONTENT_TYPE, self.kind),
            (header::CACHE_CONTROL, "private, max-age=86400, immutable"),
            (
                header::CONTENT_SECURITY_POLICY,
                "default-src 'none'; sandbox",
            ),
        ];
        (headers, self.bytes).into_response()
    }
}

impl From<Failure> for AppError {
    fn from(failure: Failure) -> Self {
        let (status, code, message) = match failure {
            Failure::Busy => (
                StatusCode::SERVICE_UNAVAILABLE,
                ErrorCode::RateLimited,
                "Too many GIFs are on their way. Try again in a moment.",
            ),
            Failure::Missing => (
                StatusCode::NOT_FOUND,
                ErrorCode::InvalidMessage,
                "There is no such GIF.",
            ),
            Failure::TooLarge => (
                StatusCode::NOT_FOUND,
                ErrorCode::MessageTooLarge,
                "This GIF is too large.",
            ),
            Failure::Unavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                ErrorCode::Internal,
                "GIFs are not available right now.",
            ),
        };
        Self::new(status, code, message)
    }
}

/// What a route for pictures serves.
#[derive(Clone, Copy)]
enum Serves {
    Files,
    Stills,
}

/// Mounted only when GIFs are on.
pub(crate) fn routes(gifs: Gifs) -> Router<AppState> {
    let body = DefaultBodyLimit::max(MAX_SEARCH_BYTES);
    let pictures = |serves| get(picture).layer(Extension(serves));
    Router::new()
        .route("/api/v1/gifs/search", post(search).layer(body))
        .route("/api/v1/gifs/file/{name}", pictures(Serves::Files))
        .route("/api/v1/gifs/still/{name}", pictures(Serves::Stills))
        .layer(Extension(gifs))
        // `Gifs::report` says it once, not again for every picture.
        .layer(map_response(|response: Response| async {
            (Extension(Reported), response)
        }))
}

async fn search(
    State(state): State<AppState>,
    Extension(gifs): Extension<Gifs>,
    ConnectInfo(remote): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Result<impl IntoResponse, AppError> {
    validate_origin(&state.config, &headers)?;
    let ip = client_ip(remote, &headers, state.config.trusted_proxy_hops).to_string();
    charge(&state, &ip, "gif-search", SEARCHES_PER_MINUTE, 1)?;
    // The Json extractor could log what it refuses.
    let search = body
        .ok()
        .and_then(|body| serde_json::from_slice(&body).ok());
    let GifSearch { pass, query, page } = search.ok_or_else(malformed)?;
    gifs.admit(&pass)?;
    if query.chars().count() > MAX_GIF_QUERY_CHARS
        || query.contains(char::is_control)
        || !(1..=LAST_PAGE).contains(&page)
    {
        return Err(malformed());
    }
    let page = unless_stopping(&state, gifs.page(query.trim(), page)).await?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(page)))
}

#[derive(Deserialize)]
struct Shown {
    pass: String,
}

async fn picture(
    State(state): State<AppState>,
    Extension(gifs): Extension<Gifs>,
    Extension(serves): Extension<Serves>,
    ConnectInfo(remote): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    name: Result<Path<String>, PathRejection>,
    shown: Result<Query<Shown>, QueryRejection>,
) -> Result<Picture, AppError> {
    // An image element sends no Origin, but a browser says who asks.
    let site = headers.get("sec-fetch-site");
    if site.is_some_and(|site| site != "same-origin" && site != "none") {
        return Err(AppError::new(
            StatusCode::FORBIDDEN,
            ErrorCode::OriginRejected,
            "GIFs are only for this site.",
        ));
    }
    let ip = client_ip(remote, &headers, state.config.trusted_proxy_hops).to_string();
    charge(&state, &ip, "gif-picture", PICTURES_PER_MINUTE, 1)?;
    gifs.admit(&shown.map_or_else(|_| String::new(), |shown| shown.0.pass))?;
    let Path(name) = name.map_err(|_| malformed())?;
    let still = still_path(&name).ok_or_else(malformed)?;
    let (path, most) = match serves {
        Serves::Files => (format!("gifs/{name}"), MAX_FILE_BYTES),
        Serves::Stills => (still, MAX_STILL_BYTES),
    };
    // Everybody pays for the largest picture first and gets the rest back. It
    // is the same for one in memory, or the budget would tell what others have
    // looked at.
    let price = most / MEGABYTE;
    charge(&state, &ip, "gif-bytes", MEGABYTES_PER_MINUTE, price)?;
    let answer = unless_stopping(&state, gifs.picture(path, most)).await;
    let used = match &answer {
        Ok(picture) => picture.bytes.len() as u32,
        Err(Failure::Busy | Failure::Missing) => 0,
        Err(_) => most,
    };
    let rest = (most - used) / MEGABYTE;
    state.rate_limits.give_back("gif-bytes", &ip, rest);
    Ok(answer?)
}

/// Waits for an answer until the server stops. By then everybody is offline,
/// and a slow provider must not make that longer.
async fn unless_stopping<T>(
    state: &AppState,
    answer: impl Future<Output = Answer<T>>,
) -> Answer<T> {
    tokio::select! {
        answer = answer => answer,
        () = state.lifecycle.stopping() => Err(Failure::Unavailable),
    }
}

fn charge(
    state: &AppState,
    ip: &str,
    scope: &str,
    limit: u32,
    events: u32,
) -> Result<(), AppError> {
    if state.rate_limits.charge(scope, ip, limit, events) {
        return Ok(());
    }
    Err(AppError::new(
        StatusCode::TOO_MANY_REQUESTS,
        ErrorCode::RateLimited,
        "Too many GIF requests.",
    ))
}

fn malformed() -> AppError {
    AppError::new(
        StatusCode::BAD_REQUEST,
        ErrorCode::InvalidMessage,
        "The GIF request is malformed.",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn the_setting_is_on_off_or_a_stand_in_on_this_computer() {
        let read = |setting: &str| provider(setting.as_ref());
        for on in ["", "on"] {
            let provider = read(on).unwrap().unwrap();
            assert_eq!(provider.api, "https://gifsnap.com");
            assert_eq!(provider.media, "https://media.gifsnap.com");
        }
        assert_eq!(read("off").unwrap(), None);
        let provider = read("http://127.0.0.1:5240").unwrap().unwrap();
        assert_eq!(provider.api, "http://127.0.0.1:5240");
        assert_eq!(provider.media, "http://127.0.0.1:5240/media");
        for wrong in [
            "ON",
            " on",
            "yes",
            "https://gifsnap.com",
            "127.0.0.1:5240",
            "https://127.0.0.1:5240",
            "http://127.0.0.1",
            "http://127.0.0.1:0",
            "http://127.0.0.1:65536",
            "http://127.0.0.1:5240/",
            "http://127.0.0.1:5240/api",
            "http://127.0.0.1:5240?a",
            "http://127.0.0.1:5240#a",
            "http://mara@127.0.0.1:5240",
            "http://mara:word@127.0.0.1:5240",
            "http://localhost:5240",
            "http://127.0.0.2:5240",
            "http://0.0.0.0:5240",
            "http://[::1]:5240",
            "http://192.168.1.2:5240",
        ] {
            let error = read(wrong).unwrap_err().to_string();
            assert!(error.starts_with("GROUPS_GIFS must be "), "{wrong}");
        }
    }

    /// One result in the shape of the provider.
    fn result(name: &str) -> Value {
        let stem = gif_stem(name).unwrap_or(name);
        json!({
            "id": "made-up-1", "title": "Otter juggles", "type": "gif", "source": "made-up",
            "url": format!("https://media.gifsnap.com/gifs/{name}"),
            "preview_url": format!("https://media.gifsnap.com/thumbnails/{stem}.webp"),
            "width": 320, "height": 200, "animated_preview": "https://example.org/a.mp4",
        })
    }

    fn page(results: Vec<Value>, more: bool, page: u32) -> Answer<GifPage> {
        let pagination = json!({
            "page": page, "limit": 24, "total": 99, "has_next": more, "next_page": 7, "offset": 0,
        });
        let answer = json!({ "data": results, "pagination": pagination, "query": "otter" });
        read_page(answer.to_string().as_bytes(), page)
    }

    /// A result with another value in one field.
    fn with(field: &str, value: impl Into<Value>) -> Value {
        let mut result = result("otter_1.gif");
        result[field] = value.into();
        result
    }

    #[test]
    fn a_result_is_passed_on_without_the_provider_s_addresses() {
        let page = page(vec![result("otter_1.gif"), result("b-2.webp")], true, 1).unwrap();
        let shown = json!({
            "gifs": [
                { "name": "otter_1.gif", "title": "Otter juggles", "width": 320, "height": 200, "still": true },
                { "name": "b-2.webp", "title": "Otter juggles", "width": 320, "height": 200, "still": true },
            ],
            "next": 2,
        });
        assert_eq!(serde_json::to_value(page).unwrap(), shown);
    }

    #[test]
    fn results_that_cannot_be_shown_are_left_out() {
        let odd = [
            with("url", "http://media.gifsnap.com/gifs/otter_1.gif"),
            with(
                "url",
                "https://media.gifsnap.com.example.org/gifs/otter_1.gif",
            ),
            with("url", "https://mara@media.gifsnap.com/gifs/otter_1.gif"),
            with("url", "https://media.gifsnap.com/gifs/more/otter_1.gif"),
            with("url", "https://media.gifsnap.com/gifs/../otter_1.gif"),
            with("url", "https://media.gifsnap.com/gifs/otter_1.gif?size=1"),
            with("url", "https://media.gifsnap.com/gifs/otter_1.mp4"),
            with("url", Value::Null),
            with("width", 0),
            with("height", 0),
            with("width", 4097),
            with("height", 4097),
            with("width", 70_000),
            with("height", -1),
            with("height", "200"),
            json!("no result at all"),
        ];
        for result in &odd {
            let page = page(vec![result.clone()], false, 1).unwrap();
            assert!(page.gifs.is_empty(), "{result}");
        }
        let mut results = odd.to_vec();
        results.push(result("otter_1.gif"));
        assert_eq!(page(results, false, 1).unwrap().gifs.len(), 1);
    }

    #[test]
    fn a_still_is_only_promised_when_the_provider_has_one() {
        for preview in [
            json!("https://media.gifsnap.com/gifs/otter_1.gif"),
            json!("https://media.gifsnap.com/thumbnails/otter_2.webp"),
            json!("https://media.gifsnap.com/thumbnails/otter_1.gif"),
            json!("https://example.org/thumbnails/otter_1.webp"),
            Value::Null,
        ] {
            let result = with("preview_url", preview.clone());
            let page = page(vec![result], false, 1).unwrap();
            assert!(!page.gifs[0].still, "{preview}");
        }
    }

    #[test]
    fn a_title_is_one_short_line() {
        for (title, shown) in [
            (Value::Null, ""),
            (json!(" \u{7}\n "), ""),
            (json!("Otter\njuggles\0"), "Otter juggles"),
            // These turn the text around, or are there and draw nothing.
            (json!("\u{202e}selgguj \u{2066} rettO"), "selgguj rettO"),
            (json!("\u{200b}Ot\u{ad}ter\u{3164}"), "Otter"),
            (json!("é".repeat(101)), &*"é".repeat(100)),
        ] {
            let page = page(vec![with("title", title)], false, 1).unwrap();
            assert_eq!(page.gifs[0].title, shown);
        }
    }

    #[test]
    fn pages_end_with_the_provider_or_at_the_last_one() {
        let next = |more, number| page(vec![], more, number).unwrap().next;
        assert_eq!(next(true, 1), Some(2));
        assert_eq!(next(false, 1), None);
        assert_eq!(next(true, 39), Some(40));
        assert_eq!(next(true, 40), None);
        let results = vec![result("otter_1.gif"); 25];
        assert_eq!(page(results, true, 1).unwrap().gifs.len(), 24);
        for answer in ["", "<html>", "[]", "{}", r#"{"data":[]}"#] {
            let page = read_page(answer.as_bytes(), 1);
            assert!(page.is_err_and(|failure| failure == Failure::Unavailable));
        }
    }

    #[tokio::test]
    async fn whoever_waited_in_vain_can_try_again() {
        let response = AppError::from(Failure::Busy).into_response();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body = axum::body::to_bytes(response.into_body(), 1024).await;
        let error: Value = serde_json::from_slice(&body.unwrap()).unwrap();
        assert_eq!(error["code"], "rate_limited");
    }

    #[test]
    fn a_picture_is_what_its_first_bytes_say() {
        assert_eq!(kind(b"GIF87a..."), Some("image/gif"));
        assert_eq!(kind(b"GIF89a"), Some("image/gif"));
        assert_eq!(kind(b"RIFF\x08\0\0\0WEBPVP8 "), Some("image/webp"));
        for other in [
            &b""[..],
            b"GIF",
            b"GIF88a...",
            b" GIF89a",
            b"RIFF\x24\0\0\0WAVEfmt ",
            b"RIFF\x24\0\0\0WEB",
            b"<html>GIF89a",
            b"\x89PNG\r\n\x1a\n",
            b"\xff\xd8\xff\xe0",
        ] {
            assert_eq!(kind(other), None, "{other:?}");
        }
    }

    #[test]
    fn a_webp_that_was_cut_off_is_no_picture() {
        let file = b"RIFF\x0c\0\0\0WEBPVP8 rest, and more";
        let whole = 8 + 12;
        for length in 0..file.len() {
            let expected = (length >= whole).then_some("image/webp");
            assert_eq!(kind(&file[..length]), expected, "{length}");
        }
    }
}
