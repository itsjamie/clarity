use super::*;
use crate::groups::{
    media_socket::Transfers,
    snapshot::{backup, restore, verify_archive},
    store::{
        files::{MAX_FILE, Transfer, Upload},
        media::{Arrived, MAX_MEDIA, PART, Signed, still, time_for},
    },
};
use clarity_protocol::{FileAction, FileRequest, FileResponse, Media, MediaKind, ReplyPreview};
use image::{ImageFormat, RgbImage};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::Cursor;

const TOTAL: u64 = 1 << 30;
const WEEK: i64 = 7 * 86400;

impl Store {
    /// The same without what open conversations have to hear.
    fn post_media(
        &mut self,
        signed: &Signed,
        arrived: &Arrived,
        now: i64,
    ) -> Result<(), GroupError> {
        self.publish_media(signed, arrived, now).map(|_| ())
    }
}

/// A video, unless `changes` say something else. Null leaves a field out.
fn upload(chat: &Channel, n: u8, changes: Value) -> Signed {
    let mut action = json!({
        "type": "uploadMedia", "nonce": Uuid::new_v4().to_string(), "body": "Look", "kind": "video",
        "name": "clip.webm", "size": 8, "milliseconds": 5000, "width": 640, "height": 360, "poster": 0
    });
    for (field, value) in changes.as_object().unwrap() {
        action[field] = value.clone();
    }
    Signed {
        key: [n; 32],
        request: FileRequest {
            acting_for: None,
            group_id: chat.group.clone(),
            channel_id: chat.id.clone(),
            action: serde_json::from_value(action).unwrap(),
        },
    }
}

fn fetch(chat: &Channel, n: u8, id: &str, preview: bool) -> Signed {
    let mut signed = upload(chat, n, json!({}));
    signed.request.action = FileAction::Fetch {
        message_id: id.into(),
        preview,
    };
    signed
}

/// The start of a WebM and then anything.
fn film(size: usize) -> Vec<u8> {
    let mut file: Vec<u8> = (0..size).map(|n| (n % 251) as u8).collect();
    file[..4].copy_from_slice(b"\x1a\x45\xdf\xa3");
    file
}

fn picture(format: ImageFormat, width: u32, height: u32) -> Vec<u8> {
    let mut out = Cursor::new(vec![]);
    RgbImage::from_fn(width, height, |x, y| image::Rgb([x as u8, y as u8, 90]))
        .write_to(&mut out, format)
        .unwrap();
    out.into_inner()
}

/// What the socket does with an upload whose bytes all come.
fn send(db: &mut Store, signed: &Signed, file: &[u8], now: i64) -> Result<(), GroupError> {
    let id = db.reserve_media(signed, TOTAL, now)?;
    let mut run = || {
        if let Some(id) = id {
            for (n, bytes) in file.chunks(PART).enumerate() {
                db.add_media_part(signed, id, n as u32 + 1, bytes, now)?;
            }
        }
        let digest = Sha256::digest(file).into();
        db.post_media(signed, &Arrived { id, digest }, now)
    };
    let result = run();
    if let Some(id) = id {
        db.drop_upload(id).unwrap();
    }
    result
}

fn newest(db: &mut Store, chat: &Channel, n: u8, now: i64) -> ChannelMessage {
    let reply = db.execute(&identity(n), &[n; 32], chat.history(None), now);
    page(reply.unwrap()).0.pop().unwrap()
}

fn count(db: &Store, sql: &str) -> i64 {
    db.0.query_row(sql, [], |r| r.get(0)).unwrap()
}
fn rows_of(db: &Store) -> (i64, i64) {
    (
        count(db, "SELECT count(*) FROM media"),
        count(db, "SELECT count(*) FROM media_parts"),
    )
}

/// Runs the cleanup to its end. No step takes more than a megabyte away.
fn sweep(db: &mut Store, now: i64) -> usize {
    let bytes = "SELECT coalesce(sum(length(bytes)),0) FROM media_parts";
    let mut steps = 0;
    let mut before = count(db, bytes);
    while db.sweep_media(now).unwrap() {
        let after = count(db, bytes);
        assert!(before - after <= 4 * PART as i64);
        before = after;
        steps += 1;
    }
    steps
}

#[test]
fn everything_an_upload_says_has_bounds() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    let voice = json!({"kind": "voice", "name": "Voice.webm", "width": null, "height": null});
    let mut ask = |kind: &Value, changes: &Value| {
        let mut all = kind.clone();
        for (field, value) in changes.as_object().unwrap() {
            all[field] = value.clone();
        }
        let id = db.reserve_media(&upload(&chat, 1, all), TOTAL, 100)?;
        db.drop_upload(id.expect("a new post")).unwrap();
        Ok(())
    };
    let long = |ending: &str| format!("{}{ending}", "x".repeat(121 - ending.len()));
    for fine in [
        json!({}),
        json!({"size": 1}),
        json!({"size": MAX_MEDIA}),
        json!({"milliseconds": 1}),
        json!({"milliseconds": 6 * 3600 * 1000}),
        json!({"width": 1, "height": 8192}),
        json!({"width": null, "height": null}),
        json!({"poster": 256 * 1024}),
        json!({"name": "Zee - zon (2).MOV"}),
        json!({"name": "a.m4v"}),
        json!({"name": "a.Mp4"}),
        json!({"name": long(".mp4")[1..]}),
    ] {
        assert_eq!(ask(&json!({}), &fine), Ok(()), "{fine}");
    }
    for bad in [
        json!({"size": 0}),
        json!({"size": MAX_MEDIA + 1}),
        json!({"milliseconds": 0}),
        json!({"milliseconds": 6 * 3600 * 1000 + 1}),
        json!({"width": 0}),
        json!({"height": 0}),
        json!({"width": 8193}),
        json!({"height": 8193}),
        json!({"width": null}),
        json!({"height": null}),
        json!({"poster": 256 * 1024 + 1}),
        json!({"waveform": [1]}),
        json!({"name": "a.png"}),
        json!({"name": "a.txt"}),
        json!({"name": "a.mkv"}),
        json!({"name": "webm"}),
        json!({"name": ".webm"}),
        json!({"name": "../a.webm"}),
        json!({"name": "a.exe.webm"}),
        json!({"name": "con.webm"}),
        json!({"name": " a.webm"}),
        json!({"name": "a\u{202e}.webm"}),
        json!({"name": long(".mp4")}),
        json!({"nonce": "1"}),
        json!({"body": " "}),
        json!({"body": "x".repeat(3073)}),
    ] {
        assert_eq!(ask(&json!({}), &bad), Err(GroupError::Invalid), "{bad}");
    }
    for fine in [
        json!({}),
        json!({"waveform": []}),
        json!({"waveform": [0, 31]}),
        json!({"waveform": vec![31; 64]}),
    ] {
        assert_eq!(ask(&voice, &fine), Ok(()), "{fine}");
    }
    for bad in [
        json!({"waveform": [32]}),
        json!({"waveform": vec![0; 65]}),
        json!({"width": 1, "height": 1}),
        json!({"poster": 1}),
        json!({"name": "a.mp4"}),
    ] {
        assert_eq!(ask(&voice, &bad), Err(GroupError::Invalid), "{bad}");
    }
    db.act(1, chat.post("first")).unwrap();
    let first = newest(&mut db, &chat, 1, 100).id;
    let mut answer = |id: &str, revision| {
        let reply = json!({"replyTo": {"id": id, "revision": revision}});
        send(&mut db, &upload(&chat, 1, reply), &film(8), 100)
    };
    assert_eq!(answer("nothing", 0), Err(GroupError::NotFound));
    assert_eq!(answer(&first, 1), Err(GroupError::NotFound));
    assert_eq!(answer(&first, 0), Ok(()));
    assert!(matches!(
        newest(&mut db, &chat, 1, 100).reply,
        Some(ReplyPreview::Visible { excerpt, .. }) if excerpt == "first"
    ));
}

#[test]
fn a_voice_message_and_a_video_show_what_was_said_about_them() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    let voice = json!({
        "kind": "voice", "name": "Voice.webm", "width": null, "height": null, "waveform": [0, 31, 7]
    });
    send(&mut db, &upload(&chat, 1, voice), &film(8), 100).unwrap();
    let shown = |kind, name: &str, waveform, sides: Option<(u16, u16)>, poster| Media::Available {
        kind,
        name: name.into(),
        size: 8,
        milliseconds: 5000,
        width: sides.map(|sides| sides.0),
        height: sides.map(|sides| sides.1),
        waveform,
        poster,
        expires_at: (100 + WEEK) as u64,
    };
    let message = newest(&mut db, &chat, 1, 100);
    let voice = shown(
        MediaKind::Voice,
        "Voice.webm",
        Some(vec![0, 31, 7]),
        None,
        false,
    );
    assert!(message.media == Some(voice) && message.attachment.is_none());
    assert_eq!(message.body, "Look");

    let signed = upload(&chat, 1, json!({"poster": 9}));
    let id = db.reserve_media(&signed, TOTAL, 100).unwrap().unwrap();
    let small = still(&picture(ImageFormat::Png, 64, 36)).unwrap();
    db.add_media_part(&signed, id, 0, &small, 100).unwrap();
    db.add_media_part(&signed, id, 1, &film(8), 100).unwrap();
    let arrived = Arrived {
        id: Some(id),
        digest: [1; 32],
    };
    db.post_media(&signed, &arrived, 100).unwrap();
    let message = newest(&mut db, &chat, 1, 100);
    let video = shown(MediaKind::Video, "clip.webm", None, Some((640, 360)), true);
    assert!(message.media == Some(video));
    // The answers to a request for the still and for the file.
    let mut ask = |preview| {
        db.transfer(
            Transfer {
                key: [1; 32],
                request: fetch(&chat, 1, &message.id, preview).request,
                upload: None,
            },
            101,
        )
        .map(|(head, bytes, _)| (head, bytes))
        .unwrap()
    };
    let (head, bytes) = ask(true);
    assert!(matches!(
        head,
        FileResponse::Media { kind: MediaKind::Video, name, size }
            if name == "still.jpg" && size as usize == small.len()
    ));
    assert_eq!(bytes, small);
    let (head, bytes) = ask(false);
    assert!(matches!(
        head,
        FileResponse::Media { kind: MediaKind::Video, name, size: 8 } if name == "clip.webm"
    ));
    assert!(bytes.is_empty());
}

#[test]
fn a_still_becomes_a_small_jpeg_and_nothing_else_passes() {
    let sides = |bytes: &[u8]| {
        assert_eq!(image::guess_format(bytes).unwrap(), ImageFormat::Jpeg);
        let small = image::load_from_memory(bytes).unwrap();
        (small.width(), small.height())
    };
    for format in [ImageFormat::Png, ImageFormat::Jpeg] {
        for (sent, kept) in [
            ((960, 540), (640, 360)),
            ((540, 960), (360, 640)),
            ((640, 640), (640, 640)),
            ((3, 2), (3, 2)),
        ] {
            assert_eq!(
                sides(&still(&picture(format, sent.0, sent.1)).unwrap()),
                kept
            );
        }
        let whole = picture(format, 64, 36);
        assert!(still(&whole[..whole.len() / 8]).is_err());
    }
    // More pixels than one still may cost in memory.
    assert!(still(&picture(ImageFormat::Jpeg, 2001, 2000)).is_err());
    // Noise is what a JPEG keeps worst. It has to fit into one part.
    let mut seed = 7u32;
    let noise = RgbImage::from_fn(640, 640, |_, _| {
        image::Rgb([0; 3].map(|_: u8| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 31) as u8 * 255
        }))
    });
    let mut png = Cursor::new(vec![]);
    noise.write_to(&mut png, ImageFormat::Png).unwrap();
    assert!(still(png.get_ref()).unwrap().len() <= PART);
    let gif = b"GIF89a\x01\0\x01\0\0\0\0,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;";
    for other in [&b""[..], b"no picture", gif, &film(64)] {
        assert_eq!(still(other), Err(GroupError::Invalid));
    }
}

/// Changes the store the way a command from somebody would.
type Change = fn(&mut Store, &Channel);

fn end(db: &mut Store, n: u8, command: GroupCommand) {
    db.act(n, command).unwrap();
}

const DELETE_CHANNEL: Change = |db, chat| {
    let (group_id, channel_id) = (chat.group.clone(), chat.id.clone());
    end(
        db,
        1,
        DeleteChannel {
            group_id,
            channel_id,
        },
    );
};
const DELETE_GROUP: Change = |db, chat| {
    let group_id = chat.group.clone();
    end(db, 1, Delete { group_id });
};

#[test]
fn whoever_loses_access_cannot_take_the_next_step_and_nothing_stays() {
    let in_group: [Change; 5] = [
        |db, chat| {
            let (group_id, code) = (chat.group.clone(), identity(2));
            end(db, 1, Kick { group_id, code });
        },
        |db, chat| {
            let (group_id, code) = (chat.group.clone(), identity(2));
            end(db, 1, Ban { group_id, code });
        },
        |db, chat| {
            let group_id = chat.group.clone();
            end(db, 2, Leave { group_id });
        },
        DELETE_CHANNEL,
        DELETE_GROUP,
    ];
    let in_direct: [Change; 4] = [
        |db, _| end(db, 1, Block { code: identity(2) }),
        |db, _| end(db, 2, Block { code: identity(1) }),
        // Leaves an archive that can be read, but nobody writes there again.
        |db, chat| {
            let id = chat.group.clone();
            end(db, 1, EndDirect { id });
        },
        |db, chat| {
            let id = chat.group.clone();
            end(db, 2, EndDirect { id });
        },
    ];
    let of_device: [Change; 2] = [
        |db, _| end(db, 2, RevokeDevice { public_key: key(3) }),
        |db, _| end(db, 1, Block { code: identity(3) }),
    ];
    let file = film(PART + 8);
    let ways = (in_group.iter().map(|way| (way, false, 2)))
        .chain(in_direct.iter().map(|way| (way, true, 2)))
        .chain(of_device.iter().map(|way| (way, true, 3)));
    for (n, (lose, direct, signer)) in ways.enumerate() {
        for steps in 0..4 {
            let mut db = Store::memory();
            let mut chat = Channel::create(&mut db);
            db.add(2, &chat.group);
            db.act(2, link(3)).unwrap();
            if direct {
                chat = super::direct::pair(&mut db, &chat.group);
            }
            let mut signed = upload(&chat, signer, json!({"size": file.len()}));
            signed.request.acting_for = (signer == 3).then(|| key(2));
            let mut id = None;
            let mut result = Ok(());
            for step in 0..4 {
                if step == steps {
                    lose(&mut db, &chat);
                }
                let part = |n: usize| file[(n - 1) * PART..].chunks(PART).next().unwrap();
                result = match step {
                    0 => db.reserve_media(&signed, TOTAL, 100).map(|new| id = new),
                    1 | 2 => db.add_media_part(&signed, id.unwrap(), step as u32, part(step), 100),
                    _ => {
                        let digest = [0; 32];
                        db.post_media(&signed, &Arrived { id, digest }, 100)
                    }
                };
                assert_eq!(result.is_err(), step == steps, "way {n}, step {step}");
                if result.is_err() {
                    break;
                }
            }
            // The reason is the one that a text message gets.
            let post = chat.post("a text message");
            let refused = if signer == 3 {
                db.delegated(3, 2, post)
            } else {
                db.act(2, post)
            };
            assert_eq!(result.unwrap_err(), refused.unwrap_err(), "way {n}");
            if let Some(id) = id {
                db.drop_upload(id).unwrap();
            }
            sweep(&mut db, 100);
            assert_eq!(rows_of(&db), (0, 0));
            let posts = "SELECT count(*) FROM channel_messages WHERE body='Look'";
            assert_eq!(count(&db, posts), 0);
        }
    }
}

#[test]
fn an_upload_that_was_given_up_or_took_too_long_takes_nothing_more() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    let signed = upload(&chat, 1, json!({"size": 2 * PART}));
    let file = film(2 * PART);
    let start = |db: &mut Store| {
        let id = db.reserve_media(&signed, TOTAL, 100).unwrap().unwrap();
        db.add_media_part(&signed, id, 1, &file[..PART], 100)
            .unwrap();
        id
    };
    let end = |id| Arrived {
        id: Some(id),
        digest: [0; 32],
    };
    let given_up = start(&mut db);
    db.drop_upload(given_up).unwrap();
    let late = start(&mut db);
    let limit = 100 + time_for(2 * PART as u32).as_secs() as i64 + 60;
    for (id, now) in [(given_up, 100), (late, limit)] {
        let part = db.add_media_part(&signed, id, 2, &file[PART..], now);
        assert_eq!(part, Err(GroupError::Unavailable));
        assert_eq!(
            db.post_media(&signed, &end(id), now),
            Err(GroupError::Unavailable)
        );
    }
    // Neither does one that lacks a part, or has one twice.
    let id = start(&mut db);
    assert_eq!(
        db.post_media(&signed, &end(id), 100),
        Err(GroupError::Unavailable)
    );
    let again = db.add_media_part(&signed, id, 1, &file[..PART], 100);
    assert_eq!(again, Err(GroupError::Unavailable));
    db.add_media_part(&signed, id, 2, &file[PART..], 100)
        .unwrap();
    db.post_media(&signed, &end(id), 100).unwrap();
    // Giving it up now changes nothing.
    db.drop_upload(id).unwrap();
    sweep(&mut db, limit);
    assert_eq!(rows_of(&db), (1, 2));
    // A still that was announced has to be there too.
    let signed = upload(&chat, 1, json!({"poster": 1}));
    let id = db.reserve_media(&signed, TOTAL, 100).unwrap().unwrap();
    db.add_media_part(&signed, id, 1, &film(8), 100).unwrap();
    assert_eq!(
        db.post_media(&signed, &end(id), 100),
        Err(GroupError::Unavailable)
    );
    assert_eq!(page(db.act(1, chat.history(None)).unwrap()).0.len(), 1);
}

#[test]
fn room_is_kept_from_the_first_step_so_no_two_uploads_pass_a_limit_together() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    db.add(2, &chat.group);
    db.act(1, link(3)).unwrap();
    let ask = |db: &mut Store, n, size: usize, poster: usize, total: usize| {
        let mut signed = upload(&chat, n, json!({"size": size, "poster": poster}));
        signed.request.acting_for = (n == 3).then(|| key(1));
        db.reserve_media(&signed, total as u64, 100)
            .map(|id| id.unwrap())
    };
    let full = Err(GroupError::ServerFull);
    assert_eq!(ask(&mut db, 1, 1, 0, 0), full);
    let total = 10 * PART;
    let first = ask(&mut db, 1, 5 * PART, 0, total).unwrap();
    let second = ask(&mut db, 2, 5 * PART, 0, total).unwrap();
    for n in [1, 2, 3] {
        assert_eq!(ask(&mut db, n, 1, 0, total), full);
    }
    // Room is back at once. The parts may go later.
    db.drop_upload(second).unwrap();
    // A still counts as one part until the server has made its own.
    assert_eq!(ask(&mut db, 2, 4 * PART + 1, 1, total), full);
    ask(&mut db, 2, 4 * PART, 1, total).unwrap();
    assert_eq!(ask(&mut db, 2, 1, 0, total), full);
    // One account, with all its devices, has a smaller limit of its own.
    db.drop_upload(first).unwrap();
    let total = TOTAL as usize;
    for n in [1, 3, 1, 3, 1] {
        ask(&mut db, n, MAX_MEDIA as usize, 0, total).unwrap();
    }
    for n in [1, 3] {
        let full = Err(GroupError::AccountFull);
        assert_eq!(ask(&mut db, n, 1, 0, total), full);
    }
    ask(&mut db, 2, 1, 0, total).unwrap();
}

#[test]
fn a_video_of_the_announced_size_fits_with_its_still_when_nothing_is_there() {
    for megabytes in [1, 50, 51, 1024] {
        let mut db = Store::memory();
        let chat = Channel::create(&mut db);
        let total = megabytes << 20;
        let size = Transfers::new(total).limits().unwrap().size;
        let signed = upload(&chat, 1, json!({"size": size, "poster": 1}));
        assert!(db.reserve_media(&signed, total, 100).is_ok(), "{megabytes}");
    }
}

#[test]
fn an_account_has_room_for_512_and_files_have_room_of_their_own() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    db.add(2, &chat.group);
    let ask = |db: &mut Store, n, size: u32| {
        db.reserve_media(&upload(&chat, n, json!({"size": size})), TOTAL, 100)
            .map(|id| id.unwrap())
    };
    let ids: Vec<_> = (0..512).map(|_| ask(&mut db, 1, 1).unwrap()).collect();
    assert_eq!(ask(&mut db, 1, 1), Err(GroupError::AccountFull));
    ask(&mut db, 2, 1).unwrap();
    db.drop_upload(ids[0]).unwrap();
    ask(&mut db, 1, 1).unwrap();
    // Pictures and text files can still be sent, up to their own limit.
    let text = vec![b'x'; MAX_FILE];
    let file = || Transfer {
        key: [1; 32],
        request: FileRequest {
            action: FileAction::Upload {
                name: "a.txt".into(),
                size: MAX_FILE as u32,
                nonce: Uuid::new_v4().to_string(),
                body: "text".into(),
            },
            ..upload(&chat, 1, json!({})).request
        },
        upload: Some(Upload::validate("a.txt".into(), text.clone()).unwrap()),
    };
    for _ in 0..8 {
        db.transfer(file(), 100).unwrap();
    }
    assert!(matches!(
        db.transfer(file(), 100),
        Err(GroupError::LimitReached)
    ));
    for id in ids {
        db.drop_upload(id).unwrap();
    }
    ask(&mut db, 1, MAX_MEDIA).unwrap();
}

#[test]
fn a_repeated_upload_succeeds_only_with_the_same_content_and_is_stored_once() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    db.act(1, link(3)).unwrap();
    let file = film(PART + 5);
    let signed = upload(&chat, 1, json!({"size": file.len()}));
    send(&mut db, &signed, &file, 100).unwrap();
    let first = newest(&mut db, &chat, 1, 100);
    // Another device may repeat it as well. It keeps nothing of its own.
    let mut linked = upload(&chat, 3, json!({}));
    linked.request.action = signed.request.action.clone();
    linked.request.acting_for = Some(key(1));
    for again in [&signed, &linked] {
        assert_eq!(db.reserve_media(again, TOTAL, 101), Ok(None));
        send(&mut db, again, &file, 101).unwrap();
    }
    let mut other = file.clone();
    other[PART] ^= 1;
    assert_eq!(
        send(&mut db, &signed, &other, 101),
        Err(GroupError::Conflict)
    );
    // Two that started before either was posted.
    let nonce = Uuid::new_v4().to_string();
    let both = [0; 2].map(|_| upload(&chat, 1, json!({"nonce": nonce})));
    let ids = both
        .each_ref()
        .map(|signed| db.reserve_media(signed, TOTAL, 101).unwrap().unwrap());
    for (signed, id) in both.iter().zip(ids) {
        db.add_media_part(signed, id, 1, &film(8), 101).unwrap();
    }
    for (signed, id) in both.iter().zip(ids) {
        let digest = [7; 32];
        let id = Some(id);
        db.post_media(signed, &Arrived { id, digest }, 101).unwrap();
    }
    for id in ids {
        db.drop_upload(id).unwrap();
    }
    sweep(&mut db, 101);
    assert_eq!(rows_of(&db), (2, 3));
    let messages = page(db.act(1, chat.history(None)).unwrap()).0;
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0], first);

    // A number belongs to one message, whatever that carries.
    let FileAction::UploadMedia { nonce, body, .. } = &signed.request.action else {
        panic!()
    };
    let mut text = chat.post(body);
    if let PostMessage { nonce: number, .. } = &mut text {
        *number = nonce.clone();
    }
    assert_eq!(db.act(1, text), Err(GroupError::Conflict));
    let plain = Transfer {
        key: [1; 32],
        request: FileRequest {
            action: FileAction::Upload {
                name: "a.txt".into(),
                size: 1,
                nonce: nonce.clone(),
                body: body.clone(),
            },
            ..signed.request.clone()
        },
        upload: Some(Upload::validate("a.txt".into(), b"x".to_vec()).unwrap()),
    };
    assert!(matches!(db.transfer(plain, 101), Err(GroupError::Conflict)));
    let text = chat.post("Look");
    let PostMessage { nonce, .. } = &text else {
        panic!()
    };
    let same = upload(&chat, 1, json!({"nonce": nonce}));
    db.act(1, text.clone()).unwrap();
    assert_eq!(
        send(&mut db, &same, &film(8), 101),
        Err(GroupError::Conflict)
    );
    // Neither a deleted message nor one that has expired comes back.
    assert_eq!(
        send(&mut db, &signed, &file, 100 + WEEK),
        Err(GroupError::Conflict)
    );
    db.act(1, chat.delete(&first.id, 0)).unwrap();
    assert_eq!(
        send(&mut db, &signed, &file, 101),
        Err(GroupError::Conflict)
    );
}

/// Sending it took minutes. An edit in that time leaves only the quote behind.
#[test]
fn a_video_that_answers_a_message_is_posted_although_that_one_changed_meanwhile() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    let change: [fn(&Channel, &str) -> GroupCommand; 2] = [
        |chat, id| chat.edit(id, 0, "better"),
        |chat, id| chat.delete(id, 0),
    ];
    for change in change {
        let first = page(db.act(1, chat.post("first")).unwrap())
            .0
            .pop()
            .unwrap()
            .id;
        let answer = json!({"replyTo": {"id": first, "revision": 0}});
        let signed = upload(&chat, 1, answer.clone());
        let id = db.reserve_media(&signed, TOTAL, 100).unwrap();
        db.add_media_part(&signed, id.unwrap(), 1, &film(8), 100)
            .unwrap();
        db.act(1, change(&chat, &first)).unwrap();
        let digest = Sha256::digest(film(8)).into();
        assert_eq!(db.post_media(&signed, &Arrived { id, digest }, 100), Ok(()));
        let posted = newest(&mut db, &chat, 1, 100);
        assert!(posted.media.is_some());
        assert!(matches!(posted.reply, Some(ReplyPreview::Unavailable)));
        // The same send succeeds again. A new one has to answer what is there now.
        assert_eq!(send(&mut db, &signed, &film(8), 100), Ok(()));
        let late = upload(&chat, 1, answer);
        assert_eq!(
            db.reserve_media(&late, TOTAL, 100),
            Err(GroupError::NotFound)
        );
    }
}

#[test]
fn a_repeated_upload_stores_nothing_when_the_first_post_goes_meanwhile() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    let signed = upload(&chat, 1, json!({}));
    send(&mut db, &signed, &film(8), 100).unwrap();
    assert_eq!(db.reserve_media(&signed, TOTAL, 100), Ok(None));
    db.configure_history(1).unwrap();
    db.act(1, chat.post("next")).unwrap();
    let digest = Sha256::digest(film(8)).into();
    assert_eq!(
        db.post_media(&signed, &Arrived { id: None, digest }, 100),
        Err(GroupError::Unavailable)
    );
    assert_eq!(page(db.act(1, chat.history(None)).unwrap()).0.len(), 1);
}

#[test]
fn every_part_is_read_only_by_those_who_see_the_message_until_it_expires() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    db.add(2, &chat.group);
    db.add(4, &chat.group);
    db.act(2, link(3)).unwrap();
    let file = film(2 * PART + 9);
    let sent = upload(&chat, 1, json!({"size": file.len()}));
    send(&mut db, &sent, &file, 100).unwrap();
    let id = newest(&mut db, &chat, 2, 100).id;
    let read = |db: &mut Store, n, part, now| {
        let mut signed = fetch(&chat, n, &id, false);
        signed.request.acting_for = (n == 3).then(|| key(2));
        db.read_media_part(&signed, part, now)
    };
    let end = 100 + WEEK;
    for n in [1, 2, 3, 4] {
        let parts = [1, 2, 3].map(|part| read(&mut db, n, part, end - 1).unwrap());
        assert!(parts.concat() == file);
    }
    // There is no still, no fourth part, and nothing for a stranger.
    for (n, part, now) in [(2, 0, 100), (2, 4, 100), (5, 1, 100), (2, 1, end)] {
        assert!(read(&mut db, n, part, now).is_err(), "{n} {part} {now}");
    }
    db.act(4, Block { code: identity(1) }).unwrap();
    assert_eq!(read(&mut db, 4, 2, 100), Err(GroupError::NotFound));
    db.act(1, Block { code: identity(3) }).unwrap();
    assert_eq!(read(&mut db, 3, 2, 100), Err(GroupError::NotFound));
    let (group_id, code) = (chat.group.clone(), identity(2));
    assert!(read(&mut db, 2, 2, 100).is_ok());
    db.act(1, Kick { group_id, code }).unwrap();
    assert!(read(&mut db, 2, 3, 100).is_err());
}

#[test]
fn the_end_of_a_direct_message_leaves_media_to_the_other_person_until_they_erase_it() {
    let mut db = Store::memory();
    let group = db.create();
    db.add(2, &group);
    let chat = super::direct::pair(&mut db, &group);
    send(&mut db, &upload(&chat, 1, json!({})), &film(8), 100).unwrap();
    let id = newest(&mut db, &chat, 2, 100).id;
    db.act(
        1,
        EndDirect {
            id: chat.group.clone(),
        },
    )
    .unwrap();
    let read = |db: &mut Store, n| db.read_media_part(&fetch(&chat, n, &id, false), 1, 100);
    assert!(read(&mut db, 1).is_err());
    assert_eq!(read(&mut db, 2).unwrap(), film(8));
    sweep(&mut db, 100);
    assert_eq!(rows_of(&db), (1, 1));
    db.act(
        2,
        EraseArchive {
            id: chat.group.clone(),
        },
    )
    .unwrap();
    assert!(read(&mut db, 2).is_err());
    sweep(&mut db, 100);
    assert_eq!(rows_of(&db), (0, 0));
}

#[test]
fn whatever_removes_a_message_takes_its_media_away_in_small_steps() {
    let ways: [Change; 4] = [
        |db, chat| {
            let id = newest(db, chat, 1, 100).id;
            end(db, 1, chat.delete(&id, 0));
        },
        |db, chat| {
            db.configure_history(1).unwrap();
            end(db, 1, chat.post("next"));
        },
        DELETE_CHANNEL,
        DELETE_GROUP,
    ];
    let file = film(9 * PART);
    for (n, remove) in ways.iter().enumerate() {
        let mut db = Store::memory();
        let chat = Channel::create(&mut db);
        let signed = upload(&chat, 1, json!({"size": file.len()}));
        send(&mut db, &signed, &file, 100).unwrap();
        assert_eq!(sweep(&mut db, 100), 0);
        remove(&mut db, &chat);
        // Its room is free at once, and nobody can read it any more.
        let sums = "SELECT count(*) FROM media WHERE expires>0 OR sequence IS NOT NULL";
        assert_eq!(count(&db, sums), 0, "way {n}");
        assert_eq!(rows_of(&db), (1, 9), "way {n}");
        assert_eq!(sweep(&mut db, 100), 3, "way {n}");
        assert_eq!(rows_of(&db), (0, 0), "way {n}");
    }
}

#[test]
fn an_expired_video_leaves_an_empty_mark_that_goes_with_its_message() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    let signed = upload(&chat, 1, json!({"size": 5 * PART}));
    send(&mut db, &signed, &film(5 * PART), 100).unwrap();
    let end = 100 + WEEK;
    assert_eq!(sweep(&mut db, end - 1), 0);
    assert!(newest(&mut db, &chat, 1, end - 1).media != Some(Media::Expired));
    // Nobody waits for the cleanup.
    let expired = newest(&mut db, &chat, 1, end);
    assert!(expired.media == Some(Media::Expired));
    for preview in [false, true] {
        let ask = Transfer {
            key: [1; 32],
            request: fetch(&chat, 1, &expired.id, preview).request,
            upload: None,
        };
        assert!(matches!(db.transfer(ask, end), Err(GroupError::NotFound)));
    }
    assert_eq!(sweep(&mut db, end), 2);
    assert_eq!(rows_of(&db), (1, 0));
    let kept = "SELECT count(*) FROM media WHERE coalesce(kind,name,size,still,milliseconds,
        width,height,waveform,digest) IS NOT NULL";
    assert_eq!(count(&db, kept), 0);
    assert!(newest(&mut db, &chat, 1, end) == expired);
    db.act(1, chat.delete(&expired.id, 0)).unwrap();
    assert_eq!(rows_of(&db), (0, 0));
}

#[test]
fn a_start_removes_what_never_became_a_message() {
    let path = std::env::temp_dir().join(format!("clarity-{}.sqlite", Uuid::new_v4()));
    let mut db = Store::open(&path).unwrap();
    let chat = Channel::create(&mut db);
    send(&mut db, &upload(&chat, 1, json!({})), &film(8), 100).unwrap();
    let signed = upload(&chat, 1, json!({"size": 2 * PART}));
    let id = db.reserve_media(&signed, TOTAL, 100).unwrap().unwrap();
    db.add_media_part(&signed, id, 1, &film(PART), 100).unwrap();
    drop(db);
    let mut db = Store::open(&path).unwrap();
    db.drop_uploads().unwrap();
    assert_eq!(sweep(&mut db, 100), 1);
    assert_eq!(rows_of(&db), (1, 1));
    assert!(matches!(
        newest(&mut db, &chat, 1, 100).media,
        Some(Media::Available { .. })
    ));
    drop(db);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_full_disk_ends_an_upload_and_the_next_one_works_when_there_is_room() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    let pages = count(&db, "PRAGMA page_count");
    let limit = |db: &Store, pages: i64| db.0.pragma_update(None, "max_page_count", pages);
    limit(&db, pages + 100).unwrap();
    let file = film(3 * PART);
    let signed = upload(&chat, 1, json!({"size": file.len()}));
    assert_eq!(
        send(&mut db, &signed, &file, 100),
        Err(GroupError::Unavailable)
    );
    assert!(page(db.act(1, chat.history(None)).unwrap()).0.is_empty());
    sweep(&mut db, 100);
    assert_eq!(rows_of(&db), (0, 0));
    limit(&db, pages + 1000).unwrap();
    send(&mut db, &signed, &file, 100).unwrap();
}

const OLD_POST: &str = "5f1c2f7e-6f0b-4b39-9d0e-0d3c1a2b4c5d";

/// Written with the scripts before media.sql, as the server before it did.
fn write_older(path: &Path, version: usize) {
    let db = Connection::open(path).unwrap();
    db.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
    for script in &MIGRATIONS[..version] {
        db.execute_batch(script).unwrap();
    }
    db.execute_batch(&format!(
        "BEGIN;
        INSERT INTO identities VALUES('{code}',x'{}');
        INSERT INTO groups VALUES('group','Friends','{code}');
        INSERT INTO members(group_id,code) VALUES('group','{code}');
        INSERT INTO channels VALUES('chat','group','general','text');
        INSERT INTO channel_messages(id,channel,author,signer,nonce,body,sent_at)
        VALUES('{OLD_POST}','chat','{code}','{code}','{OLD_POST}','an old note',50);
        INSERT INTO attachments(sequence,expires,name,kind,payload)
        VALUES(1,{WEEK},'note.txt','text',x'6869');
        COMMIT;",
        "01".repeat(32),
        code = identity(1),
    ))
    .unwrap();
}

#[test]
fn an_older_database_keeps_its_messages_and_a_failed_script_leaves_it_as_it_was() {
    let path = std::env::temp_dir().join(format!("clarity-{}.sqlite", Uuid::new_v4()));
    let creates = |script: &&str| script.contains("CREATE TABLE media (");
    let version = MIGRATIONS.iter().position(creates).unwrap();
    write_older(&path, version);
    let state = |db: &Connection| {
        let schema = "SELECT sql FROM sqlite_schema WHERE sql IS NOT NULL ORDER BY name";
        let schema: Vec<String> = rows(db, schema, [], |r| r.get(0)).unwrap();
        let version: usize = db
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        (version, schema)
    };
    // The last statement of the script fails, after the tables are there.
    let db = Connection::open(&path).unwrap();
    db.execute_batch(
        "CREATE TRIGGER release_media AFTER DELETE ON bans BEGIN DELETE FROM bans; END;",
    )
    .unwrap();
    let before = state(&db);
    assert!(Store::open(&path).is_err());
    assert_eq!(state(&db), before);
    assert_eq!(before.0, version);
    db.execute_batch("DROP TRIGGER release_media").unwrap();
    drop(db);

    let mut db = Store::open(&path).unwrap();
    assert_eq!(state(&db.0).0, MIGRATIONS.len());
    let chat = Channel {
        group: "group".into(),
        id: "chat".into(),
    };
    let old = newest(&mut db, &chat, 1, 100);
    assert_eq!((old.body.as_str(), old.sent_at), ("an old note", 50));
    assert!(old.media.is_none() && old.attachment.is_some());
    let file = Transfer {
        key: [1; 32],
        request: fetch(&chat, 1, OLD_POST, false).request,
        upload: None,
    };
    assert_eq!(db.transfer(file, 100).unwrap().1, b"hi");
    send(&mut db, &upload(&chat, 1, json!({})), &film(8), 100).unwrap();
    assert!(newest(&mut db, &chat, 1, 100).media.is_some());
    drop(db);
    std::fs::remove_file(path).unwrap();
}

/// A database on disk with a voice message and a video with a still.
fn recorded(path: &Path) -> (Store, Channel) {
    let mut db = Store::open(path).unwrap();
    let chat = Channel::create(&mut db);
    db.add(2, &chat.group);
    let voice = json!({"kind": "voice", "name": "Voice.webm", "width": null, "height": null});
    send(&mut db, &upload(&chat, 2, voice), &film(8), 100).unwrap();
    let file = film(2 * PART + 7);
    let signed = upload(&chat, 1, json!({"size": file.len(), "poster": 1}));
    let id = db.reserve_media(&signed, TOTAL, 100).unwrap().unwrap();
    let small = still(&picture(ImageFormat::Png, 64, 36)).unwrap();
    for (part, bytes) in std::iter::once(&small[..])
        .chain(file.chunks(PART))
        .enumerate()
    {
        db.add_media_part(&signed, id, part as u32, bytes, 100)
            .unwrap();
    }
    let digest = [1; 32];
    let id = Some(id);
    db.post_media(&signed, &Arrived { id, digest }, 100)
        .unwrap();
    (db, chat)
}

#[test]
fn a_backup_holds_media_and_whatever_was_on_its_way_or_going_does_not_spoil_it() {
    let root = std::env::temp_dir().join(format!("clarity-{}", Uuid::new_v4()));
    std::fs::create_dir(&root).unwrap();
    let [live, archive, restored] = ["live", "archive", "restored"].map(|name| root.join(name));
    let (mut db, chat) = recorded(&live);
    // Two have expired. Of the second, some parts are still there.
    for parts in [1, 6] {
        let old = upload(&chat, 1, json!({"size": parts * PART}));
        send(&mut db, &old, &film(parts * PART), 100).unwrap();
        db.0.execute_batch("UPDATE media SET expires=99 WHERE id=(SELECT max(id) FROM media)")
            .unwrap();
        assert!(db.sweep_media(100).unwrap());
    }
    // One is deleted, and one is still coming.
    send(&mut db, &upload(&chat, 1, json!({})), &film(8), 100).unwrap();
    let id = newest(&mut db, &chat, 1, 100).id;
    db.act(1, chat.delete(&id, 0)).unwrap();
    let coming = upload(&chat, 1, json!({"size": 2 * PART}));
    let id = db.reserve_media(&coming, TOTAL, 100).unwrap().unwrap();
    db.add_media_part(&coming, id, 1, &film(PART), 100).unwrap();
    assert_eq!(rows_of(&db), (6, 5 + 2 + 1 + 1));

    let digest = backup(&live, &archive).unwrap();
    assert_eq!(verify_archive(&archive, &digest).unwrap(), digest);
    assert_eq!(restore(&archive, &restored, &digest).unwrap(), digest);
    let mut copy = Store::open(&restored).unwrap();
    copy.drop_uploads().unwrap();
    sweep(&mut copy, 100);
    assert_eq!(rows_of(&copy), (4, 5));
    let history = page(copy.act(2, chat.history(None)).unwrap()).0;
    assert!(history == page(db.act(2, chat.history(None)).unwrap()).0);
    let mut read = |message: &ChannelMessage, part| {
        copy.read_media_part(&fetch(&chat, 2, &message.id, false), part, 100)
            .unwrap()
    };
    assert_eq!(read(&history[0], 1), film(8));
    let parts = [1, 2, 3].map(|part| read(&history[1], part));
    assert!(parts.concat() == film(2 * PART + 7));
    assert!(image::load_from_memory(&read(&history[1], 0)).is_ok());
    for expired in &history[2..] {
        assert!(expired.media == Some(Media::Expired));
    }
    assert_eq!(history.len(), 4);
    drop((db, copy));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_backup_with_damaged_media_fails_the_check_without_naming_it() {
    let root = std::env::temp_dir().join(format!("clarity-{}", Uuid::new_v4()));
    std::fs::create_dir(&root).unwrap();
    let [live, sound, damaged] = ["live", "sound", "damaged"].map(|name| root.join(name));
    let (db, _) = recorded(&live);
    let digest = backup(&live, &sound).unwrap();
    assert_eq!(verify_archive(&sound, &digest).unwrap(), digest);
    let video = "media=(SELECT id FROM media WHERE kind='video')";
    let content = "invalid media content";
    for (damage, reason) in [
        (
            format!("DELETE FROM media_parts WHERE part=2 AND {video}"),
            "missing media part",
        ),
        (
            format!("DELETE FROM media_parts WHERE part=3 AND {video}"),
            content,
        ),
        (
            format!("DELETE FROM media_parts WHERE part=0 AND {video}"),
            "missing media part",
        ),
        (
            format!("UPDATE media_parts SET bytes=x'00' WHERE part=0 AND {video}"),
            content,
        ),
        (
            format!("UPDATE media_parts SET bytes=x'00' WHERE part=3 AND {video}"),
            content,
        ),
        (
            "UPDATE media_parts SET bytes=zeroblob(8) WHERE length(bytes)=8".into(),
            content,
        ),
        (
            "UPDATE media SET size=size+1 WHERE kind='voice'".into(),
            content,
        ),
        (
            "UPDATE media SET still=still+1 WHERE kind='video'".into(),
            content,
        ),
        (
            "UPDATE media SET name='a.mp4' WHERE kind='video'".into(),
            content,
        ),
        (
            "UPDATE media SET name='a.mp4' WHERE kind='voice'".into(),
            "media type mismatch",
        ),
        (
            "UPDATE media SET name='private.txt'".into(),
            "invalid media name",
        ),
        (
            "INSERT INTO attachments(sequence,expires,name,kind,payload)
             SELECT sequence,1,'a.txt','text',x'61' FROM media"
                .into(),
            "media on a deleted or non-text post or beside an attachment",
        ),
    ] {
        std::fs::copy(&sound, &damaged).unwrap();
        let copy = Connection::open(&damaged).unwrap();
        copy.execute_batch(&damage).unwrap();
        drop(copy);
        let digest = format!("{:x}", Sha256::digest(std::fs::read(&damaged).unwrap()));
        let error = verify_archive(&damaged, &digest).unwrap_err().to_string();
        assert_eq!(error, reason, "{damage}");
    }
    drop(db);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_waiting_command_gets_its_turn_after_one_step_of_a_removal() {
    use crate::groups::{Counters, Job, next_job};
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    let signed = upload(&chat, 1, json!({"size": 9 * PART}));
    send(&mut db, &signed, &film(9 * PART), 100).unwrap();
    let id = newest(&mut db, &chat, 1, 100).id;
    db.act(1, chat.delete(&id, 0)).unwrap();
    let (queue, mut jobs) = tokio::sync::mpsc::channel(1);
    let counters = Counters::default();
    let mut next = |db: &mut Store| next_job(&mut jobs, db, &counters);
    queue.blocking_send(Job::ExpireFiles).unwrap();
    assert!(matches!(next(&mut db), Some(Job::ExpireFiles)));
    assert_eq!(rows_of(&db), (1, 5));
    // While nobody waits, it goes on to the end.
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(500));
            queue.blocking_send(Job::Shutdown).unwrap();
        });
        assert!(matches!(next(&mut db), Some(Job::Shutdown)));
    });
    assert_eq!(rows_of(&db), (0, 0));
}
