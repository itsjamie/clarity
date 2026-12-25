//! GIFs from end to end. A stand-in on this computer plays the provider, and
//! nothing here asks the real one.
use super::*;
use axum::{
    Router,
    body::Body,
    extract::{Path, State},
    http::{StatusCode, Uri, header},
    response::{IntoResponse, Response},
    routing::get,
};
use futures_util::{future::join_all, stream::FuturesUnordered};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// How long the provider takes for some answers.
const WAIT: Duration = Duration::from_millis(200);

/// Remembers what it was asked. The name of a picture, or the words and the
/// page of a search, decide how it answers.
#[derive(Clone, Default)]
struct Provider {
    asked: Arc<Mutex<Vec<String>>>,
    /// Lets the slow answers go.
    open: Arc<tokio::sync::Notify>,
    /// How many requests with slow answers are open.
    slow: Arc<AtomicUsize>,
}

/// A request with a slow answer. It ends early when the server hangs up.
struct Slow(Arc<AtomicUsize>);

impl Slow {
    async fn wait(provider: &Provider) {
        let open = provider.open.notified();
        provider.slow.fetch_add(1, Relaxed);
        let _slow = Self(provider.slow.clone());
        open.await;
    }
}

impl Drop for Slow {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Relaxed);
    }
}

impl Provider {
    /// Returns what GROUPS_GIFS needs to be.
    async fn start() -> (Self, String) {
        let provider = Self::default();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let setting = format!("http://{}", listener.local_addr().unwrap());
        let app = Router::new()
            .route("/api/v1/gifs/{list}", get(results))
            .route("/media/{folder}/{name}", get(media))
            .with_state(provider.clone());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (provider, setting)
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }

    /// Waits until this many requests with slow answers are open.
    async fn slow(&self, open: usize) {
        let changed = async {
            while self.slow.load(Relaxed) != open {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let limit = Duration::from_secs(5);
        tokio::time::timeout(limit, changed).await.unwrap();
    }
}

async fn results(State(provider): State<Provider>, uri: Uri) -> Response {
    provider.asked.lock().unwrap().push(uri.to_string());
    let asked = |what: &str| uri.query().unwrap().contains(what);
    if asked("down") {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    } else if asked("page=13&") {
        return StatusCode::BAD_REQUEST.into_response();
    } else if asked("page=14&") {
        return StatusCode::NOT_FOUND.into_response();
    } else if asked("q=wait") {
        tokio::time::sleep(WAIT).await;
    } else if asked("q=slow") {
        Slow::wait(&provider).await;
    }
    let result = |name: &str, preview: &str| {
        json!({
            "id": "made-up", "title": "Otter juggles", "type": "gif", "source": "made-up",
            "url": format!("https://media.gifsnap.com/gifs/{name}"),
            "preview_url": format!("https://media.gifsnap.com/{preview}"),
            "width": 320, "height": 200,
        })
    };
    let data = [
        result("otter_1.gif", "thumbnails/otter_1.webp"),
        result("otter-2.webp", "gifs/otter-2.webp"),
        result("../otter.gif", "thumbnails/otter.webp"),
    ];
    let pagination = json!({ "page": 1, "limit": 24, "total": 99, "has_next": true });
    axum::Json(json!({ "data": data, "pagination": pagination })).into_response()
}

async fn media(
    State(provider): State<Provider>,
    uri: Uri,
    name: Path<(String, String)>,
) -> Response {
    provider.asked.lock().unwrap().push(uri.to_string());
    let bytes = |size: usize| {
        let mut bytes = b"GIF89a".to_vec();
        bytes.resize(size, 0);
        // Only the server's own look at the content counts, not this.
        ([(header::CONTENT_TYPE, "text/html")], bytes).into_response()
    };
    let html = [(header::CONTENT_TYPE, "image/gif")];
    let (stem, _) = name.0.1.split_once('.').unwrap();
    match stem.split_once('_').unwrap_or((stem, "")) {
        ("size", size) => bytes(size.trim_end_matches(char::is_alphabetic).parse().unwrap()),
        ("webp", _) => b"RIFF\x08\0\0\0WEBPVP8 ".into_response(),
        ("gone", _) => StatusCode::NOT_FOUND.into_response(),
        ("down", _) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
        ("moved", _) => axum::response::Redirect::to("/media/gifs/otter_1.gif").into_response(),
        ("page", _) => (html, "<html><script>alert(1)</script></html>").into_response(),
        ("cut", _) => {
            let parts = [Ok("GIF89a"), Err(std::io::Error::other("made up"))];
            Body::from_stream(futures_util::stream::iter(parts)).into_response()
        }
        ("wait", _) => {
            tokio::time::sleep(WAIT).await;
            bytes(9)
        }
        ("slow", _) => {
            Slow::wait(&provider).await;
            bytes(9)
        }
        _ => bytes(9),
    }
}

/// A server with one group, and the pass that its snapshot carries.
struct Lab {
    provider: Provider,
    server: TestServer,
    state: AppState,
    pass: String,
    client: reqwest::Client,
}

/// Creates a group and returns the pass, if its snapshot has one.
async fn create_group(server: &TestServer, owner: &Identity) -> Option<String> {
    let mut socket = login(server, owner).await;
    let create = Cmd::Create {
        name: "Friends".into(),
    };
    run(&mut socket, create).await.unwrap();
    list(&mut socket).await.remove(0).gifs
}

async fn lab() -> Lab {
    let (provider, setting) = Provider::start().await;
    let owner = Identity::new();
    // So a test can come from several addresses.
    let configure = |config: &mut AppConfig| config.trusted_proxy_hops = 1;
    let (server, state) = start_with_gifs(":memory:".as_ref(), &owner, configure, &setting).await;
    let pass = create_group(&server, &owner).await.unwrap();
    let client = reqwest::Client::new();
    Lab {
        provider,
        server,
        state,
        pass,
        client,
    }
}

impl Lab {
    /// Searches the way an app does.
    async fn search(&self, body: impl Into<reqwest::Body>) -> reqwest::Response {
        let address = format!("{}/api/v1/gifs/search", self.server.base_url);
        let request = self.client.post(address).body(body);
        let request = request.header("origin", &self.server.base_url);
        request.send().await.unwrap()
    }

    fn body(&self, query: &str, page: u32) -> String {
        json!({ "pass": self.pass, "query": query, "page": page }).to_string()
    }

    /// Loads a picture the way an image element does, without an Origin.
    async fn load(&self, path: &str) -> reqwest::Response {
        self.picture(reqwest::Method::GET, path, "192.0.2.1").await
    }

    async fn picture(&self, method: reqwest::Method, path: &str, from: &str) -> reqwest::Response {
        let address = format!("{}/api/v1/gifs/{path}", self.server.base_url);
        let request = self.client.request(method, address);
        let request = request.query(&[("pass", &self.pass)]);
        let request = request.header("x-forwarded-for", from);
        request.send().await.unwrap()
    }

    async fn metric(&self, name: &str) -> u64 {
        use tower::ServiceExt;
        let request = http::Request::get("/metrics").body(Body::empty()).unwrap();
        let metrics = clarity_server::metrics::router(self.state.clone());
        let body = metrics.oneshot(request).await.unwrap().into_body();
        let bytes = axum::body::to_bytes(body, 8192).await.unwrap();
        let text = std::str::from_utf8(&bytes).unwrap();
        let line = text.lines().find_map(|line| line.strip_prefix(name));
        line.unwrap().trim().parse().unwrap()
    }
}

/// Checks the status and the code, and that an answer says no more than that.
async fn refused(response: reqwest::Response, status: u16, code: &str) {
    assert_eq!(response.status().as_u16(), status);
    assert_eq!(response.headers()["cache-control"], "no-store");
    let error: Value = response.json().await.unwrap();
    assert_eq!(error["code"], code);
    let message = error["message"].as_str().unwrap();
    for detail in ["gifsnap", "127.0.0.1", "otter", "made up"] {
        assert!(!message.to_lowercase().contains(detail), "{message}");
    }
}

#[tokio::test]
async fn every_snapshot_carries_the_pass_while_gifs_are_on() {
    let (_, setting) = Provider::start().await;
    let mut passes = vec![];
    for setting in [setting.as_str(), setting.as_str(), "off"] {
        let [owner, friend] = std::array::from_fn(|_| Identity::new());
        let (server, _state) = start_with_gifs(":memory:".as_ref(), &owner, |_| {}, setting).await;
        let mut a = login(&server, &owner).await;
        let mut b = login(&server, &friend).await;
        let create = |name: &str| Cmd::Create { name: name.into() };
        run(&mut a, create("Friends")).await.unwrap();
        run(&mut a, create("Others")).await.unwrap();
        let groups = list(&mut a).await;
        let pass = groups[0].gifs.clone();
        let carried = |groups: &[GroupSnapshot], count: usize| {
            assert_eq!(groups.len(), count);
            assert!(groups.iter().all(|group| group.gifs == pass));
        };
        carried(&groups, 2);
        // Nobody gets it before they are in a group.
        carried(&list(&mut b).await, 0);
        let group_id = groups[0].id.clone();
        let invite = Cmd::CreateInvite {
            group_id: group_id.clone(),
            ttl_seconds: 60,
        };
        let GroupReply::InviteCreated { token, groups, .. } = run(&mut a, invite).await.unwrap()
        else {
            panic!("no invitation")
        };
        carried(&groups, 2);
        run(&mut b, Cmd::Redeem { token }).await.unwrap();
        carried(&list(&mut b).await, 1);

        // Direct messages have it from the request to the archive.
        let code = owner.code();
        run(&mut b, Cmd::RequestDirect { group_id, code })
            .await
            .unwrap();
        let groups = list(&mut b).await;
        carried(&groups, 2);
        let id = groups[1].id.clone();
        run(&mut a, Cmd::AcceptDirect { id: id.clone() })
            .await
            .unwrap();
        carried(&list(&mut a).await, 3);
        let query = "?watch=roster&archives=1";
        let mut c = hello_with_query(&server, &friend, IDENTITY_CONTEXT_GROUPS, query).await;
        recv(&mut c).await;
        carried(&list(&mut c).await, 2);
        run(&mut a, Cmd::EndDirect { id }).await.unwrap();
        let pushed = frame(&mut c).await;
        let pushed: GroupResponse = serde_json::from_str(&pushed).unwrap();
        let GroupResult::Ok {
            reply: GroupReply::Snapshot { groups },
        } = pushed.result
        else {
            panic!("no snapshot")
        };
        carried(&groups, 2);
        let state = &groups[1].direct.as_ref().unwrap().state;
        assert_eq!(*state, clarity_protocol::DirectState::Archived);
        passes.push(pass);
    }
    let [Some(first), Some(second), None] = passes.as_slice() else {
        panic!("{passes:?}")
    };
    // 128 bits, and new with every start.
    assert_eq!(first.len(), 22);
    assert_ne!(first, second);
}

async fn frame(socket: &mut ClientWebSocket) -> String {
    loop {
        let frame = tokio::time::timeout(Duration::from_secs(5), socket.next()).await;
        if let Message::Text(text) = frame.unwrap().unwrap().unwrap() {
            return text.to_string();
        }
    }
}

#[tokio::test]
async fn a_server_without_gifs_has_no_routes_for_them() {
    let owner = Identity::new();
    let (server, _state) = start(":memory:".as_ref(), &owner).await;
    let client = reqwest::Client::new();
    let base = format!("{}/api/v1/gifs", server.base_url);
    for request in [
        client
            .post(format!("{base}/search"))
            .header("origin", &server.base_url),
        client.get(format!("{base}/file/otter_1.gif?pass=")),
        client.get(format!("{base}/still/otter_1.gif?pass=")),
    ] {
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), 404);
        let error: Value = response.json().await.unwrap();
        assert_eq!(error["message"], "API route not found.");
    }
}

#[tokio::test]
async fn members_search_and_look_through_trending_gifs() {
    let lab = lab().await;
    let shown = json!({
        "gifs": [
            { "name": "otter_1.gif", "title": "Otter juggles", "width": 320, "height": 200, "still": true },
            { "name": "otter-2.webp", "title": "Otter juggles", "width": 320, "height": 200, "still": false },
        ],
        "next": 3,
    });
    for (query, asked) in [
        ("  ", "trending?page=2&limit=24"),
        (
            " héy & otter ",
            "search?q=h%C3%A9y+%26+otter&page=2&limit=24",
        ),
    ] {
        // The second time it is known already.
        for _ in 0..2 {
            let response = lab.search(lab.body(query, 2)).await;
            assert_eq!(response.status(), 200);
            assert_eq!(response.headers()["cache-control"], "no-store");
            assert_eq!(response.json::<Value>().await.unwrap(), shown);
        }
        let asked = format!("/api/v1/gifs/{asked}");
        assert_eq!(lab.provider.asked().pop(), Some(asked));
    }
    assert_eq!(lab.provider.asked().len(), 2);
    let longest = "é".repeat(80);
    assert_eq!(lab.search(lab.body(&longest, 40)).await.status(), 200);
    assert_eq!(lab.provider.asked().len(), 3);
}

#[tokio::test]
async fn a_search_needs_an_origin_a_pass_and_sensible_words() {
    let lab = lab().await;
    let address = format!("{}/api/v1/gifs/search", lab.server.base_url);
    let plain = lab.client.post(&address).body(lab.body("otter", 1));
    let foreign = plain
        .try_clone()
        .unwrap()
        .header("origin", "https://example.org");
    for request in [plain, foreign] {
        refused(request.send().await.unwrap(), 403, "origin_rejected").await;
    }
    for pass in ["", "otter", &lab.pass[1..], &format!("{}A", lab.pass)] {
        let body = json!({ "pass": pass, "query": "otter", "page": 1 });
        let response = lab.search(body.to_string()).await;
        refused(response, 403, "authorization_denied").await;
    }
    let pass = &lab.pass;
    for body in [
        "".to_owned(),
        "otter".to_owned(),
        json!({ "query": "otter", "page": 1 }).to_string(),
        json!({ "pass": pass, "page": 1 }).to_string(),
        json!({ "pass": pass, "query": "otter" }).to_string(),
        json!({ "pass": pass, "query": "otter", "page": "1" }).to_string(),
        json!({ "pass": pass, "query": "otter", "page": -1 }).to_string(),
        json!({ "pass": pass, "query": "otter", "page": 1, "more": 1 }).to_string(),
        lab.body("otter", 0),
        lab.body("otter", 41),
        lab.body(&"é".repeat(81), 1),
        lab.body(&" ".repeat(81), 1),
        lab.body("otter\n", 1),
        lab.body("ot\0ter", 1),
        lab.body(&"o".repeat(4096), 1),
    ] {
        refused(lab.search(body).await, 400, "invalid_message").await;
    }
    assert!(lab.provider.asked().is_empty());
}

#[tokio::test]
async fn members_load_files_and_stills() {
    let lab = lab().await;
    for (path, kind, size, asked) in [
        ("file/otter_1.gif", "image/gif", 9, "gifs/otter_1.gif"),
        (
            "still/otter_1.gif",
            "image/gif",
            9,
            "thumbnails/otter_1.webp",
        ),
        ("still/webp.gif", "image/webp", 16, "thumbnails/webp.webp"),
        (
            "file/size_8388608.webp",
            "image/gif",
            8 << 20,
            "gifs/size_8388608.webp",
        ),
        (
            "still/size_131072.webp",
            "image/gif",
            128 << 10,
            "thumbnails/size_131072.webp",
        ),
    ] {
        for _ in 0..2 {
            let response = lab.load(path).await;
            assert_eq!(response.status(), 200, "{path}");
            for (name, value) in [
                ("content-type", kind),
                ("cache-control", "private, max-age=86400, immutable"),
                ("x-content-type-options", "nosniff"),
                ("content-security-policy", "default-src 'none'; sandbox"),
            ] {
                assert_eq!(response.headers()[name], value);
            }
            assert_eq!(response.bytes().await.unwrap().len(), size);
        }
        let asked = format!("/media/{asked}");
        assert_eq!(lab.provider.asked().pop(), Some(asked));
    }
    assert_eq!(lab.provider.asked().len(), 5);
}

#[tokio::test]
async fn a_picture_needs_a_pass_a_plain_name_and_the_right_site() {
    let lab = lab().await;
    let address = format!("{}/api/v1/gifs/file/otter_1.gif", lab.server.base_url);
    for (site, allowed) in [
        ("same-origin", true),
        ("none", true),
        ("same-site", false),
        ("cross-site", false),
        ("", false),
    ] {
        let request = lab.client.get(format!("{address}?pass={}", lab.pass));
        let response = request.header("sec-fetch-site", site).send().await.unwrap();
        if allowed {
            assert_eq!(response.status(), 200);
        } else {
            refused(response, 403, "origin_rejected").await;
        }
    }
    assert_eq!(lab.provider.asked().len(), 1);
    let twice = format!("?pass={0}&pass={0}", lab.pass);
    for query in ["", "?", "?pass=", "?pass=otter", "?word=1", &twice] {
        let response = lab.client.get(format!("{address}{query}")).send().await;
        refused(response.unwrap(), 403, "authorization_denied").await;
    }
    for name in [
        "%2e%2e",
        "..%2fotter.gif",
        "%2e%2e%2f%2e%2e%2fapi%2fv1%2fgifs%2ftrending",
        "..%5cotter.gif",
        "more%2fotter.gif",
        "%2fotter.gif",
        "otter.gif%3fsize=1",
        "otter.gif%23a",
        "otter.gif%00",
        "otter.png",
        ".gif",
        "%ff.gif",
        "%252e%252e.gif",
        &format!("{}.gif", "a".repeat(157)),
    ] {
        for route in ["file", "still"] {
            let path = format!("/api/v1/gifs/{route}/{name}?pass={}", lab.pass);
            let answer = raw(&lab.server, &path).await;
            assert!(answer.starts_with("HTTP/1.1 400 "), "{path}: {answer}");
            assert!(answer.contains(r#""code":"invalid_message""#));
        }
    }
    for path in [
        "file/more/otter.gif",
        "file/../../otter.gif",
        "file/",
        "more/otter.gif",
    ] {
        let path = format!("/api/v1/gifs/{path}?pass={}", lab.pass);
        let answer = raw(&lab.server, &path).await;
        assert!(answer.starts_with("HTTP/1.1 404 "), "{path}: {answer}");
    }
    assert_eq!(lab.provider.asked().len(), 1);
}

/// Sends a path as it is. Other clients resolve the dots before they ask.
async fn raw(server: &TestServer, path: &str) -> String {
    let mut stream = TcpStream::connect(server.host()).await.unwrap();
    let host = server.host();
    let request = format!("GET {path} HTTP/1.1\r\nhost: {host}\r\nconnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).await.unwrap();
    answer
}

#[tokio::test]
async fn a_provider_that_misbehaves_only_costs_the_gif() {
    let lab = lab().await;
    let unusable = [
        "file/down.gif",
        "file/moved.gif",
        "file/page.gif",
        "file/cut.gif",
    ];
    // An error stands for some seconds, so the provider is not asked again.
    for _ in 0..2 {
        for path in unusable {
            refused(lab.load(path).await, 503, "internal").await;
        }
        refused(lab.load("file/gone.gif").await, 404, "invalid_message").await;
        refused(lab.search(lab.body("down", 1)).await, 503, "internal").await;
    }
    let asked = lab.provider.asked();
    assert_eq!(asked.len(), 6, "{asked:?}");
    assert_eq!(lab.metric("clarity_group_gif_requests_total").await, 6);
    // That a GIF is gone is an answer.
    assert_eq!(lab.metric("clarity_group_gif_errors_total").await, 5);
    assert_eq!(lab.load("file/otter_1.gif").await.status(), 200);
}

#[tokio::test]
async fn a_picture_that_is_too_large_is_no_outage() {
    let lab = lab().await;
    for path in ["file/size_8388609.gif", "still/size_131073.gif"] {
        for _ in 0..2 {
            refused(lab.load(path).await, 404, "message_too_large").await;
        }
    }
    assert_eq!(lab.provider.asked().len(), 2);
    assert_eq!(lab.metric("clarity_group_gif_errors_total").await, 0);
}

#[tokio::test]
async fn refused_words_find_nothing_but_a_lost_search_is_an_outage() {
    let lab = lab().await;
    // The provider refuses page 13, and does not know page 14.
    let response = lab.search(lab.body("otter", 13)).await;
    assert_eq!(response.status(), 200);
    let nothing = json!({ "gifs": [] });
    assert_eq!(response.json::<Value>().await.unwrap(), nothing);
    assert_eq!(lab.metric("clarity_group_gif_errors_total").await, 0);
    for (query, page) in [("otter", 14), ("", 14), ("", 13)] {
        refused(lab.search(lab.body(query, page)).await, 503, "internal").await;
    }
    assert_eq!(lab.metric("clarity_group_gif_errors_total").await, 3);
}

#[tokio::test]
async fn nobody_can_measure_what_others_have_looked_at() {
    let lab = lab().await;
    for _ in 0..2 {
        let asked = Instant::now();
        assert_eq!(lab.load("file/wait.gif").await.status(), 200);
        assert!(asked.elapsed() >= WAIT);
        let asked = Instant::now();
        assert_eq!(lab.search(lab.body("wait", 1)).await.status(), 200);
        assert!(asked.elapsed() >= WAIT);
    }
    // The second time both came from memory.
    assert_eq!(lab.provider.asked().len(), 2);
}

#[tokio::test]
async fn a_slow_provider_does_not_hold_up_a_stop() {
    let lab = lab().await;
    let load = lab.load("file/slow.gif");
    let search = lab.search(lab.body("slow", 1));
    let stop = async {
        lab.provider.slow(2).await;
        lab.state.lifecycle.stop();
    };
    let answers = async { tokio::join!(load, search, stop) };
    let limit = Duration::from_secs(5);
    let (load, search, ()) = tokio::time::timeout(limit, answers).await.unwrap();
    refused(load, 503, "internal").await;
    refused(search, 503, "internal").await;
    lab.provider.slow(0).await;
    assert_eq!(lab.metric("clarity_group_gif_errors_total").await, 0);
}

#[tokio::test]
async fn people_who_want_the_same_picture_share_one_request() {
    let lab = Arc::new(lab().await);
    let load = || {
        let lab = lab.clone();
        tokio::spawn(async move { lab.load("file/slow.gif").await.bytes().await.unwrap() })
    };
    let askers = [load(), load(), load()];
    lab.provider.slow(1).await;
    settle().await;
    lab.provider.open.notify_waiters();
    for asker in askers {
        assert_eq!(asker.await.unwrap().len(), 9);
    }
    assert_eq!(lab.provider.asked(), ["/media/gifs/slow.gif"]);
}

/// Lets the server handle what it was just sent. It takes many short waits,
/// because a busy computer could sleep through a long one.
async fn settle() {
    for _ in 0..10 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test]
async fn the_work_ends_when_the_last_asker_goes_away() {
    let lab = lab().await;
    let ask = async || {
        let mut stream = TcpStream::connect(lab.server.host()).await.unwrap();
        let (host, pass) = (lab.server.host(), &lab.pass);
        let path = format!("/api/v1/gifs/file/slow.gif?pass={pass}");
        let request = format!("GET {path} HTTP/1.1\r\nhost: {host}\r\n\r\n");
        stream.write_all(request.as_bytes()).await.unwrap();
        settle().await;
        stream
    };
    let (first, second) = (ask().await, ask().await);
    lab.provider.slow(1).await;
    drop((first, second));
    lab.provider.slow(0).await;

    // Starting over is no error, and the one who stays gets the picture.
    let first = ask().await;
    let mut second = ask().await;
    drop(first);
    settle().await;
    lab.provider.slow(1).await;
    lab.provider.open.notify_waiters();
    let mut status = [0; 15];
    second.read_exact(&mut status).await.unwrap();
    assert_eq!(&status, b"HTTP/1.1 200 OK");
    assert_eq!(lab.provider.asked().len(), 2);
    assert_eq!(lab.metric("clarity_group_gif_errors_total").await, 0);
}

#[tokio::test]
async fn an_address_has_a_budget_for_searches_and_one_for_pictures() {
    let lab = lab().await;
    let searches = (0..60).map(|_| lab.search(lab.body("otter", 1)));
    for response in join_all(searches).await {
        assert_eq!(response.status(), 200);
    }
    let response = lab.search(lab.body("otter", 1)).await;
    refused(response, 429, "rate_limited").await;
    for _ in 0..15 {
        for response in join_all((0..60).map(|_| lab.load("still/otter_1.gif"))).await {
            assert_eq!(response.status(), 200);
        }
    }
    for path in ["still/otter_1.gif", "file/otter_1.gif"] {
        refused(lab.load(path).await, 429, "rate_limited").await;
    }
    assert_eq!(lab.provider.asked().len(), 2);
}

#[tokio::test]
async fn an_address_pays_for_the_bytes_of_its_pictures() {
    let lab = lab().await;
    let (get, head) = (reqwest::Method::GET, reqwest::Method::HEAD);
    let (one, two, three) = ("198.51.100.1", "198.51.100.2", "198.51.100.3");
    let known = "file/otter_1.gif";
    assert_eq!(lab.load(known).await.status(), 200);

    // As long as nobody knows its size, a GIF counts as 8 MB. So 128 can be on
    // their way, and one more is refused before any of them is here.
    let loads = (0..129).map(|_| lab.picture(get.clone(), "file/slow.gif", one));
    let mut loads: FuturesUnordered<_> = loads.collect();
    refused(loads.next().await.unwrap(), 429, "rate_limited").await;
    // Other people and small pictures do not notice.
    for (path, from) in [(known, two), ("still/otter_1.gif", one)] {
        let response = lab.picture(get.clone(), path, from).await;
        assert_eq!(response.status(), 200);
    }
    lab.provider.slow(1).await;
    lab.provider.open.notify_waiters();
    while let Some(response) = loads.next().await {
        assert_eq!(response.status(), 200);
    }
    assert_eq!(lab.picture(get, known, one).await.status(), 200);

    // Large ones stay counted, even for somebody who only wants the headers.
    let large = "file/size_8388608.gif";
    let looks = (0..128).map(|_| lab.picture(head.clone(), large, three));
    for response in join_all(looks).await {
        assert_eq!(response.status(), 200);
    }
    assert_eq!(lab.picture(head, known, three).await.status(), 429);
}

#[tokio::test]
async fn the_cache_has_a_limit_and_forgets_what_nobody_uses() {
    let lab = lab().await;
    let load = async |letter: char| {
        let response = lab.load(&format!("file/size_8388608{letter}.gif")).await;
        assert_eq!(response.status(), 200);
    };
    assert_eq!(lab.metric("clarity_group_gif_cache_bytes").await, 0);
    for letter in 'a'..='g' {
        load(letter).await;
    }
    let seven = lab.metric("clarity_group_gif_cache_bytes").await;
    assert!((7 * 8_388_608..64 << 20).contains(&seven));
    // The eighth takes the place of the second, because the first is in use.
    for letter in ['a', 'h', 'a', 'h'] {
        load(letter).await;
    }
    assert_eq!(lab.metric("clarity_group_gif_cache_bytes").await, seven);
    assert_eq!(lab.provider.asked().len(), 8);
    load('b').await;
    assert_eq!(lab.provider.asked().len(), 9);
}

#[tokio::test]
async fn the_policy_for_the_web_app_does_not_change() {
    let lab = lab().await;
    let page = lab.client.get(&lab.server.base_url).send().await.unwrap();
    assert_eq!(
        page.headers()["content-security-policy"],
        "default-src 'self'; base-uri 'none'; frame-ancestors 'none'; object-src 'none'; \
         script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; \
         media-src 'self' blob:; connect-src 'self' ws: wss:; form-action 'self'"
    );
}

/// The real program with its own database. All that it says goes to a file,
/// and it ends with the test.
struct Program {
    child: std::process::Child,
    folder: std::path::PathBuf,
    server: TestServer,
}

impl Program {
    async fn start(owner: &Identity, settings: &[(&str, &str)]) -> Self {
        let folder = std::env::temp_dir().join(format!("clarity-gifs-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&folder).unwrap();
        let log = std::fs::File::create(folder.join("log")).unwrap();
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = free.local_addr().unwrap().to_string();
        drop(free);
        let base_url = format!("http://{address}");
        let child = command(owner, &folder, settings)
            .env("APP_BIND_ADDRESS", &address)
            .env("PUBLIC_BASE_URL", &base_url)
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap();
        let task = tokio::spawn(async {});
        let program = Self {
            child,
            folder,
            server: TestServer { base_url, task },
        };
        let listens = async {
            while TcpStream::connect(&address).await.is_err() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        let limit = Duration::from_secs(20);
        tokio::time::timeout(limit, listens).await.unwrap();
        program
    }

    fn stop(&mut self) -> String {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
        std::fs::read_to_string(self.folder.join("log")).unwrap()
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn command(
    owner: &Identity,
    folder: &std::path::Path,
    settings: &[(&str, &str)],
) -> std::process::Command {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_clarity-server"));
    command
        .env("APP_ENV", "development")
        .env("LOG_LEVEL", "trace")
        .env("GROUPS_CREATOR_KEY", owner.public_key_b64())
        .env("GROUPS_DB_PATH", folder.join("groups.sqlite3"))
        .env_remove("GROUPS_GIFS")
        .env_remove("SSL_CERT_DIR")
        .envs(settings.iter().copied());
    command
}

#[tokio::test]
async fn the_log_never_says_what_people_look_for() {
    let (provider, setting) = Provider::start().await;
    let owner = Identity::new();
    let mut program = Program::start(&owner, &[("GROUPS_GIFS", &setting)]).await;
    let pass = create_group(&program.server, &owner).await.unwrap();
    let base = format!("{}/api/v1/gifs", program.server.base_url);
    let client = reqwest::Client::new();
    let search = |body: String| {
        let request = client.post(format!("{base}/search")).body(body);
        let request = request.header("origin", &program.server.base_url);
        async { request.send().await.unwrap().status().as_u16() }
    };
    let body = |query: &str| json!({ "pass": pass, "query": query, "page": 1 }).to_string();
    let wrong = json!({ "pass": pass, "query": "Zebra", "page": "Zebra" }).to_string();
    assert_eq!(search(body("Zebra crossing")).await, 200);
    assert_eq!(search(body("Zebra down")).await, 503);
    assert_eq!(search(body("Zebra\n")).await, 400);
    assert_eq!(search(wrong).await, 400);
    for (picture, status) in [
        ("file/quokka_1.gif", 200),
        ("still/quokka_1.gif", 200),
        ("file/gone_quokka.gif", 404),
        ("file/down_quokka.gif", 503),
        ("file/moved_quokka.gif", 503),
        ("file/page_quokka.gif", 503),
        ("file/cut_quokka.gif", 503),
        ("file/quokka.png", 400),
        ("file/..%2fquokka.gif", 400),
    ] {
        let address = format!("{base}/{picture}?pass={pass}");
        let response = client.get(address).send().await.unwrap();
        assert_eq!(response.status(), status, "{picture}");
    }
    let refused = client.get(format!("{base}/file/quokka_1.gif?pass=quokka"));
    assert_eq!(refused.send().await.unwrap().status(), 403);
    assert_eq!(provider.asked().len(), 9);

    let log = program.stop().to_lowercase();
    assert!(log.contains("clarity-server ready") && log.contains("trace"));
    for word in ["zebra", "crossing", "quokka", "otter"] {
        let line = log.lines().find(|line| line.contains(word));
        assert_eq!(line, None);
    }
    // An outage is one warning, not an error for every picture.
    let count = |text: &str| log.lines().filter(|line| line.contains(text)).count();
    assert_eq!(count("the gif provider cannot be reached"), 1);
    assert_eq!(count("response failed"), 0);
}

#[tokio::test]
async fn gifs_are_on_unless_the_setting_turns_them_off() {
    // Nobody searches here, so nothing asks the real provider.
    for (settings, on) in [
        (&[][..], true),
        (&[("GROUPS_GIFS", "")], true),
        (&[("GROUPS_GIFS", "off")], false),
    ] {
        let owner = Identity::new();
        let program = Program::start(&owner, settings).await;
        let pass = create_group(&program.server, &owner).await;
        assert_eq!(pass.is_some(), on, "{settings:?}");
    }
}

#[tokio::test]
async fn a_computer_without_usable_certificates_only_lacks_gifs() {
    let (provider, setting) = Provider::start().await;
    let file = std::env::temp_dir().join(format!("clarity-gifs-{}.pem", uuid::Uuid::new_v4()));
    let rubbish = "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n";
    std::fs::write(&file, rubbish).unwrap();
    let certificates = ("SSL_CERT_FILE", file.to_str().unwrap());
    let owner = Identity::new();
    let program = Program::start(&owner, &[("GROUPS_GIFS", &setting), certificates]).await;
    std::fs::remove_file(&file).unwrap();
    let pass = create_group(&program.server, &owner).await.unwrap();
    let address = format!("{}/api/v1/gifs/file/otter_1.gif", program.server.base_url);
    let response = reqwest::get(format!("{address}?pass={pass}"))
        .await
        .unwrap();
    refused(response, 503, "internal").await;
    assert!(provider.asked().is_empty());
}

#[test]
fn a_wrong_setting_stops_the_server_with_a_clear_message() {
    let folder = std::env::temp_dir().join(format!("clarity-gifs-{}", uuid::Uuid::new_v4()));
    for wrong in [
        "yes",
        "http://mara@127.0.0.1:5240",
        "http://127.0.0.1:5240/api",
    ] {
        let mut command = command(&Identity::new(), &folder, &[("GROUPS_GIFS", wrong)]);
        let output = command
            .env("APP_BIND_ADDRESS", "127.0.0.1:0")
            .output()
            .unwrap();
        assert!(!output.status.success());
        let error = String::from_utf8(output.stderr).unwrap();
        let message = "GROUPS_GIFS must be on, off or http://127.0.0.1:<port>";
        assert!(error.contains(message), "{error}");
    }
}
