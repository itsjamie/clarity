//! Voice messages and videos over real sockets, against a database on disk
//! that the tests look into.
use super::*;
use clarity_protocol::{Media, MediaKind, MediaLimits, media_words};
use std::path::PathBuf;

const PART: usize = 256 * 1024;

struct Lab {
    path: PathBuf,
    server: TestServer,
    state: AppState,
    people: [Identity; 2],
    chats: [ClientWebSocket; 2],
    group_id: String,
    channel_id: String,
}

/// A group of two. Files may be sent more often than people do.
async fn lab() -> Lab {
    let path = std::env::temp_dir().join(format!("clarity-{}.sqlite3", uuid::Uuid::new_v4()));
    let people = [Identity::new(), Identity::new()];
    let (server, state) = start(&path, &people[0]).await;
    let mut chats = [
        login(&server, &people[0]).await,
        login(&server, &people[1]).await,
    ];
    let name = "Friends".into();
    run(&mut chats[0], Cmd::Create { name }).await.unwrap();
    let group = list(&mut chats[0]).await.remove(0);
    let text = clarity_protocol::ChannelKind::Text;
    let channel = group.channels.iter().find(|c| c.kind == text).unwrap();
    let channel_id = channel.id.clone();
    let invite = Cmd::CreateInvite {
        group_id: group.id.clone(),
        ttl_seconds: 300,
    };
    let GroupReply::InviteCreated { token, .. } = run(&mut chats[0], invite).await.unwrap() else {
        panic!()
    };
    run(&mut chats[1], Cmd::Redeem { token }).await.unwrap();
    Lab {
        path,
        server,
        state,
        people,
        chats,
        group_id: group.id,
        channel_id,
    }
}

impl Lab {
    fn request(&self, action: FileAction) -> FileRequest {
        FileRequest {
            acting_for: None,
            group_id: self.group_id.clone(),
            channel_id: self.channel_id.clone(),
            action,
        }
    }

    fn video(&self, name: &str, size: usize, still: usize) -> FileRequest {
        self.request(FileAction::UploadMedia {
            nonce: uuid::Uuid::new_v4().to_string(),
            body: media_words(MediaKind::Video, 5000),
            reply_to: None,
            kind: MediaKind::Video,
            name: name.into(),
            size: size as u32,
            milliseconds: 5000,
            width: Some(640),
            height: Some(360),
            waveform: None,
            poster: still as u32,
        })
    }

    async fn ask(&self, n: usize, request: &FileRequest) -> (ClientWebSocket, FileResponse) {
        let mut socket = open(&self.server, &self.people[n], request).await;
        let answer = reply(&mut socket).await;
        (socket, answer)
    }

    async fn ready(&self, n: usize, request: &FileRequest) -> ClientWebSocket {
        let (socket, answer) = self.ask(n, request).await;
        assert!(matches!(answer, FileResponse::Ready));
        socket
    }

    async fn refused(&self, n: usize, request: &FileRequest) -> GroupError {
        let FileResponse::Error { error } = self.ask(n, request).await.1 else {
            panic!("not refused")
        };
        error
    }

    async fn messages(&mut self, n: usize) -> Vec<clarity_protocol::ChannelMessage> {
        let history = Cmd::History {
            group_id: self.group_id.clone(),
            channel_id: self.channel_id.clone(),
            before: None,
        };
        let GroupReply::Messages { messages, .. } = run(&mut self.chats[n], history).await.unwrap()
        else {
            panic!()
        };
        messages
    }

    /// Waits until the database holds this many rows of media and parts.
    async fn settles_at(&self, media: i64, parts: i64) {
        let db = rusqlite::Connection::open(&self.path).unwrap();
        let count = || {
            let sql = "SELECT (SELECT count(*) FROM media),(SELECT count(*) FROM media_parts)";
            db.query_row(sql, [], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
        };
        for _ in 0..200 {
            if count() == (media, parts) {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        assert_eq!(count(), (media, parts));
    }

    async fn end(self) {
        self.state.lifecycle.stop();
        self.state.shutdown_presence().await;
        drop((self.server, self.state, self.chats));
        let _ = std::fs::remove_file(self.path);
    }
}

async fn feed(socket: &mut ClientWebSocket, bytes: &[u8]) {
    for chunk in bytes.chunks(4096) {
        socket
            .feed(Message::Binary(chunk.to_vec().into()))
            .await
            .unwrap();
    }
    socket.flush().await.unwrap();
}

/// The bytes that follow an answer, in full chunks up to the last.
async fn body(socket: &mut ClientWebSocket, size: usize) -> Vec<u8> {
    let mut bytes = vec![];
    while bytes.len() < size {
        let Message::Binary(chunk) = frame(socket).await else {
            panic!("missing chunk")
        };
        assert_eq!(chunk.len(), (size - bytes.len()).min(4096));
        bytes.extend_from_slice(&chunk);
    }
    bytes
}

fn film(size: usize) -> Vec<u8> {
    let mut file: Vec<u8> = (0..size).map(|n| (n % 251) as u8).collect();
    file[..4].copy_from_slice(b"\x1a\x45\xdf\xa3");
    file
}

/// A PNG that fills a chunk and a part of the next.
fn small_still() -> Vec<u8> {
    let noise = |x: u32, y: u32| image::Rgb([x * y, x * x, y * y].map(|n| n as u8));
    let still = png(&image::RgbImage::from_fn(80, 45, noise));
    assert!((4097..8192).contains(&still.len()), "{}", still.len());
    still
}

fn png(image: &image::RgbImage) -> Vec<u8> {
    let mut out = std::io::Cursor::new(vec![]);
    image.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

fn boxed(kind: &[u8], body: &[u8]) -> Vec<u8> {
    [&(body.len() as u32 + 8).to_be_bytes()[..], kind, body].concat()
}

#[tokio::test]
async fn the_page_may_ask_for_the_microphone_only_where_somebody_can_use_it() {
    let policy = async |server: &TestServer| {
        let page = reqwest::get(&server.base_url).await.unwrap();
        page.headers()["permissions-policy"].clone()
    };
    let rooms = spawn_server().await;
    assert_eq!(
        policy(&rooms).await,
        "camera=(), microphone=(), display-capture=(self)"
    );
    // It has no calls, but voice messages.
    let lab = lab().await;
    assert_eq!(
        policy(&lab.server).await,
        "camera=(), microphone=(self), display-capture=(self)"
    );
    lab.end().await;
}

#[tokio::test]
async fn a_video_comes_after_its_still_and_goes_out_again_without_its_place() {
    let mut lab = lab().await;
    for chat in &mut lab.chats {
        let limits = list(chat).await[0].media;
        assert_eq!(limits, Some(MediaLimits { size: 50 << 20 }));
    }
    let place = b"+52.0907+005.1214/";
    let film = |notes: Vec<u8>| {
        let sound: Vec<u8> = (0..2 * PART).map(|n| (n % 253) as u8).collect();
        let film = [boxed(b"mvhd", &[1; 100]), notes].concat();
        [
            boxed(b"ftyp", b"isom"),
            boxed(b"mdat", &sound),
            boxed(b"moov", &film),
        ]
        .concat()
    };
    let sent = film(boxed(b"udta", place));
    let still = png(&image::RgbImage::new(900, 900));
    let request = lab.video("holiday.mp4", sent.len(), still.len());
    let mut socket = lab.ready(0, &request).await;
    feed(&mut socket, &still).await;
    feed(&mut socket, &sent).await;
    let FileAction::UploadMedia { nonce, .. } = &request.action else {
        panic!()
    };
    assert!(matches!(
        reply(&mut socket).await,
        FileResponse::Stored { nonce: stored } if stored == *nonce
    ));
    let message = lab.messages(1).await.remove(0);
    assert_eq!(message.body, "Video (0:05)");
    let Some(Media::Available {
        size, poster: true, ..
    }) = message.media
    else {
        panic!("no video")
    };
    assert_eq!(size as usize, sent.len());
    let mut fetch = lab.request(FileAction::Fetch {
        message_id: message.id.clone(),
        preview: false,
    });
    let (mut socket, head) = lab.ask(1, &fetch).await;
    assert!(matches!(
        head,
        FileResponse::Media { kind: MediaKind::Video, name, size }
            if name == "holiday.mp4" && size as usize == sent.len()
    ));
    let clean = film(boxed(b"free", &[0; 18]));
    assert!(body(&mut socket, sent.len()).await == clean);
    if let FileAction::Fetch { preview, .. } = &mut fetch.action {
        *preview = true;
    }
    let (mut socket, head) = lab.ask(1, &fetch).await;
    let FileResponse::Media { name, size, .. } = head else {
        panic!("no still")
    };
    assert_eq!(name, "still.jpg");
    let still = image::load_from_memory(&body(&mut socket, size as usize).await).unwrap();
    assert_eq!((still.width(), still.height()), (640, 640));
    lab.end().await;
}

#[tokio::test]
async fn a_connection_that_ends_at_any_point_leaves_nothing_and_frees_its_slot() {
    let mut lab = lab().await;
    let still = small_still();
    let file = film(PART + 5000);
    let request = lab.video("clip.webm", file.len(), still.len());
    let all = [&still[..], &file].concat();
    let (first, second) = (4096, still.len());
    // More often than one account has slots. The last chunk never comes.
    for end in [0, first, second, second + PART, all.len() - 904] {
        let mut socket = lab.ready(0, &request).await;
        feed(&mut socket, &all[..end.min(second)]).await;
        feed(&mut socket, &all[end.min(second)..end]).await;
        // Without a goodbye, as when a phone loses its network.
        drop(socket);
        lab.settles_at(0, 0).await;
    }
    assert!(lab.messages(1).await.is_empty());
    lab.end().await;
}

#[tokio::test]
async fn a_transfer_too_many_is_refused_only_once_its_request_is_here() {
    let lab = lab().await;
    let nothing = lab.request(FileAction::Fetch {
        message_id: uuid::Uuid::new_v4().to_string(),
        preview: false,
    });
    for _ in 0..24 {
        assert_eq!(lab.refused(0, &nothing).await, GroupError::NotFound);
    }
    let (query, who) = ("?transfer=1", &lab.people[0]);
    let mut socket = hello_with_query(&lab.server, who, IDENTITY_CONTEXT_GROUPS, query).await;
    recv(&mut socket).await;
    // A connection that closes while the request is on its way takes the answer with it.
    let soon = std::time::Duration::from_millis(200);
    assert!(tokio::time::timeout(soon, socket.next()).await.is_err());
    send(&mut socket, serde_json::to_value(&nothing).unwrap()).await;
    assert!(matches!(
        reply(&mut socket).await,
        FileResponse::Error {
            error: GroupError::RateLimited
        }
    ));
    lab.end().await;
}

#[tokio::test]
async fn a_lost_answer_can_be_asked_for_again_but_not_with_other_content() {
    let mut lab = lab().await;
    let still = small_still();
    let file = film(PART + 5000);
    let request = lab.video("clip.webm", file.len(), still.len());
    let mut other_file = file.clone();
    other_file[PART] ^= 1;
    let mut other_words = request.clone();
    if let FileAction::UploadMedia { milliseconds, .. } = &mut other_words.action {
        *milliseconds += 1;
    }
    let conflict = Some(GroupError::Conflict);
    for (request, file, refusal) in [
        (&request, &file, None),
        (&request, &file, None),
        (&request, &other_file, conflict),
        (&other_words, &file, conflict),
    ] {
        let mut socket = lab.ready(0, request).await;
        feed(&mut socket, &still).await;
        feed(&mut socket, file).await;
        let error = match reply(&mut socket).await {
            FileResponse::Stored { .. } => None,
            FileResponse::Error { error } => Some(error),
            _ => panic!("no answer"),
        };
        assert_eq!(error, refusal);
        lab.settles_at(1, 3).await;
    }
    assert_eq!(lab.messages(1).await.len(), 1);
    lab.end().await;
}

#[tokio::test]
async fn whoever_is_removed_while_sending_or_receiving_is_cut_off_within_a_part() {
    let mut lab = lab().await;
    // More than any connection holds on its way.
    let file = film(12 << 20);
    let request = lab.video("clip.webm", file.len(), 0);
    let mut socket = lab.ready(0, &request).await;
    feed(&mut socket, &file).await;
    assert!(matches!(
        reply(&mut socket).await,
        FileResponse::Stored { .. }
    ));
    let message_id = lab.messages(1).await.remove(0).id;
    let fetch = lab.request(FileAction::Fetch {
        message_id,
        preview: false,
    });
    let (mut download, head) = lab.ask(1, &fetch).await;
    assert!(matches!(head, FileResponse::Media { .. }));
    let mut upload = lab.ready(1, &request).await;
    feed(&mut upload, &file[..PART]).await;
    lab.settles_at(2, 48 + 1).await;
    let kick = Cmd::Kick {
        group_id: lab.group_id.clone(),
        code: lab.people[1].code(),
    };
    run(&mut lab.chats[0], kick).await.unwrap();
    // The answer comes while most of the file is still to be sent.
    feed(&mut upload, &file[PART..2 * PART]).await;
    let denied = |answer| {
        matches!(
            answer,
            FileResponse::Error {
                error: GroupError::Forbidden
            }
        )
    };
    assert!(denied(reply(&mut upload).await));
    lab.settles_at(1, 48).await;
    let mut received = 0;
    let answer = loop {
        match frame(&mut download).await {
            Message::Binary(chunk) => received += chunk.len(),
            Message::Text(text) => break serde_json::from_str(&text).unwrap(),
            _ => panic!("no reason"),
        }
    };
    assert!(denied(answer));
    assert!(received < file.len() && received.is_multiple_of(PART));
    lab.end().await;
}

/// Nothing of it is stored, so only a check of its own can end it.
#[tokio::test]
async fn a_repeated_send_is_cut_off_within_a_part_as_well() {
    let mut lab = lab().await;
    let file = film(3 * PART);
    let request = lab.video("clip.webm", file.len(), 0);
    let mut first = lab.ready(1, &request).await;
    feed(&mut first, &file).await;
    assert!(matches!(
        reply(&mut first).await,
        FileResponse::Stored { .. }
    ));
    let mut again = lab.ready(1, &request).await;
    let kick = Cmd::Kick {
        group_id: lab.group_id.clone(),
        code: lab.people[1].code(),
    };
    run(&mut lab.chats[0], kick).await.unwrap();
    feed(&mut again, &file[..PART]).await;
    assert!(matches!(
        reply(&mut again).await,
        FileResponse::Error {
            error: GroupError::Forbidden
        }
    ));
    lab.end().await;
}

#[tokio::test]
async fn frames_that_do_not_fit_and_wrong_content_end_an_upload_with_the_reason() {
    let lab = lab().await;
    let still = small_still();
    let file = film(2 * PART);
    let junk = vec![b'x'; still.len()];
    let binary = |bytes: &[u8]| Message::Binary(bytes.to_vec().into());
    for (still, frames) in [
        (0, vec![binary(&file[..4095])]),
        (0, vec![binary(&file[..4097])]),
        (0, vec![binary(&[])]),
        (0, vec![Message::text("stop")]),
        // The still has a last chunk of its own.
        (100, vec![binary(&file[..4096])]),
        // Wrong from the first bytes on, so the rest need not come.
        (0, vec![binary(&vec![b'x'; 4096])]),
        (junk.len(), junk.chunks(4096).map(binary).collect()),
    ] {
        let mut socket = lab
            .ready(0, &lab.video("clip.webm", file.len(), still))
            .await;
        for frame in frames {
            socket.send(frame).await.unwrap();
        }
        assert!(matches!(
            reply(&mut socket).await,
            FileResponse::Error {
                error: GroupError::Invalid
            }
        ));
        lab.settles_at(0, 0).await;
    }
    // Somebody who goes on sending for a while still reads the reason.
    let mut socket = lab.ready(0, &lab.video("clip.mp4", file.len(), 0)).await;
    feed(&mut socket, &file).await;
    assert!(matches!(
        reply(&mut socket).await,
        FileResponse::Error {
            error: GroupError::Invalid
        }
    ));
    lab.end().await;
}

#[tokio::test]
async fn videos_have_slots_of_their_own_two_for_each_account() {
    use tower::ServiceExt;
    let mut lab = lab().await;
    let video = lab.video("clip.webm", 8, 0);
    let text = lab.request(FileAction::Upload {
        name: "plans.txt".into(),
        size: 1,
        nonce: uuid::Uuid::new_v4().to_string(),
        body: "Weekend".into(),
    });
    let mut open = vec![];
    for n in [0, 0, 1, 1] {
        open.push(lab.ready(n, &video).await);
        if open.len() == 2 {
            assert_eq!(lab.refused(0, &video).await, GroupError::Busy);
        }
    }
    // Now the server has no slot left, whoever asks. Other files have theirs.
    let third = Identity::new();
    lab.people[0] = third;
    assert_eq!(lab.refused(0, &video).await, GroupError::Busy);
    let mut file = lab.ready(1, &text).await;
    file.send(Message::Binary(vec![b'x'].into())).await.unwrap();
    assert!(matches!(
        reply(&mut file).await,
        FileResponse::Stored { .. }
    ));
    let metrics = async |state: &AppState| {
        let request = http::Request::get("/metrics").body(axum::body::Body::empty());
        let response = clarity_server::metrics::router(state.clone())
            .oneshot(request.unwrap())
            .await
            .unwrap();
        let bytes = axum::body::to_bytes(response.into_body(), 8192).await;
        String::from_utf8(bytes.unwrap().to_vec()).unwrap()
    };
    let shown = metrics(&lab.state).await;
    for line in [
        "clarity_group_media_transfers 4",
        "clarity_group_media_busy_total 1",
    ] {
        assert!(shown.lines().any(|shown| shown == line), "{line}");
    }
    open.truncate(3);
    lab.settles_at(3, 0).await;
    let mut socket = lab.ready(1, &video).await;
    feed(&mut socket, &film(8)).await;
    assert!(matches!(
        reply(&mut socket).await,
        FileResponse::Stored { .. }
    ));
    lab.end().await;
}
