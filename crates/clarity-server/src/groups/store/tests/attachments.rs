use super::*;
use crate::groups::store::files::{MAX_FILE, Transfer, Upload, open_image};
use clarity_protocol::{Attachment, FileAction, FileKind, FileRequest, FileResponse};
use image::{ImageDecoder, ImageEncoder, ImageFormat, RgbImage, codecs::png::PngEncoder};
use std::io::Cursor;

fn image(format: ImageFormat) -> Vec<u8> {
    let mut data = Cursor::new(vec![]);
    RgbImage::new(640, 360).write_to(&mut data, format).unwrap();
    data.into_inner()
}

fn upload(chat: &Channel, name: &str, data: &[u8]) -> FileRequest {
    FileRequest {
        acting_for: None,
        group_id: chat.group.clone(),
        channel_id: chat.id.clone(),
        action: FileAction::Upload {
            name: name.into(),
            size: data.len() as u32,
            nonce: Uuid::new_v4().to_string(),
            body: "New picture".into(),
        },
    }
}

fn publish(request: &FileRequest, data: &[u8]) -> Transfer {
    let FileAction::Upload { name, .. } = &request.action else {
        panic!()
    };
    Transfer {
        key: [1; 32],
        request: request.clone(),
        upload: Some(Upload::validate(name.clone(), data.to_vec()).unwrap()),
    }
}

fn fetch(chat: &Channel, id: &str, n: u8, preview: bool) -> Transfer {
    Transfer {
        key: [n; 32],
        request: FileRequest {
            acting_for: None,
            group_id: chat.group.clone(),
            channel_id: chat.id.clone(),
            action: FileAction::Fetch {
                message_id: id.into(),
                preview,
            },
        },
        upload: None,
    }
}

#[test]
fn rejects_paths_devices_mime_mismatches_truncated_images_and_oversize_files() {
    for name in [
        "../abc.txt",
        "a.exe.txt",
        "CON.txt",
        "lpt1.JPG",
        "a.svg",
        "a.html",
        "a.png",
        "a.jpg",
        "a\\b.txt",
        "a\u{202e}exe.txt",
    ] {
        assert!(Upload::validate(name.into(), b"abc".to_vec()).is_err());
    }
    for bytes in [vec![], vec![0], vec![255], vec![b'x'; MAX_FILE + 1]] {
        assert!(Upload::validate("a.txt".into(), bytes).is_err());
    }
    let png = image(ImageFormat::Png);
    assert!(Upload::validate("a.jpg".into(), png.clone()).is_err());
    assert!(Upload::validate("a.png".into(), png[..40].to_vec()).is_err());
    assert!(Upload::validate("a.png".into(), png).is_ok());
}

#[test]
fn a_small_png_cannot_inflate_its_color_profile_past_the_metadata_limit() {
    let with_profile = |size: usize| {
        let mut data = vec![];
        let mut encoder = PngEncoder::new(&mut data);
        encoder.set_icc_profile(vec![0; size]).unwrap();
        RgbImage::new(16, 16).write_with_encoder(encoder).unwrap();
        data
    };
    let kept = |data: &[u8]| {
        open_image(data, ImageFormat::Png)
            .unwrap()
            .icc_profile()
            .unwrap()
            .map(|profile| profile.len())
    };
    let ordinary = with_profile(512 * 1024);
    assert_eq!(kept(&ordinary), Some(512 * 1024));
    let bomb = with_profile(64 * 1024 * 1024);
    assert!(bomb.len() < MAX_FILE);
    assert_eq!(kept(&bomb), None);
    // Previews never depend on the profile.
    let plain = Upload::validate("a.png".into(), ordinary).unwrap();
    let skipped = Upload::validate("a.png".into(), bomb).unwrap();
    assert_eq!(plain.preview, skipped.preview);
}

#[test]
fn previews_apply_the_rotation_a_phone_camera_records() {
    // Orientation 6 asks viewers to turn the picture a quarter clockwise.
    let exif = b"Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
    let plain = image(ImageFormat::Jpeg);
    let mut rotated = plain[..2].to_vec();
    rotated.extend([0xff, 0xe1]);
    rotated.extend((exif.len() as u16 + 2).to_be_bytes());
    rotated.extend(exif);
    rotated.extend(&plain[2..]);
    for (data, size) in [(plain, (384, 216)), (rotated, (216, 384))] {
        let preview = Upload::validate("a.jpg".into(), data).unwrap().preview;
        let preview = image::load_from_memory(&preview.unwrap()).unwrap();
        assert_eq!((preview.width(), preview.height()), size);
    }
}

#[test]
fn accepts_a_full_size_camera_photo_but_not_a_larger_image() {
    let photo = |w, h| {
        let mut data = std::io::Cursor::new(vec![]);
        RgbImage::new(w, h)
            .write_to(&mut data, ImageFormat::Jpeg)
            .unwrap();
        Upload::validate("photo.jpg".into(), data.into_inner())
    };
    assert!(photo(4032, 3024).unwrap().preview.is_some());
    assert!(photo(3024, 4032).is_ok());
    assert!(photo(4200, 3000).is_err());
}

#[test]
fn files_follow_visibility_and_preview_only_discloses_a_fresh_thumbnail() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    db.add(2, &chat.group);
    db.act(2, link(3)).unwrap();
    let data = image(ImageFormat::Jpeg);
    let request = upload(&chat, "group.jpg", &data);
    db.transfer(publish(&request, &data), 100).unwrap();
    let (messages, _) = page(db.act(2, chat.history(None)).unwrap());
    assert!(
        matches!(&messages[0].attachment,Some(Attachment::Available{kind:FileKind::Jpeg,size,..}) if *size==data.len() as u32)
    );
    let id = &messages[0].id;
    let linked = || {
        let mut job = fetch(&chat, id, 3, true);
        job.request.acting_for = Some(key(2));
        job
    };
    let (reply, thumb) = db.transfer(linked(), 101).unwrap();
    assert!(matches!(
        reply,
        FileResponse::Content {
            kind: FileKind::Png,
            ..
        }
    ));
    assert_eq!(image::load_from_memory(&thumb).unwrap().width(), 384);
    assert_eq!(
        db.transfer(fetch(&chat, id, 2, false), 101).unwrap().1,
        data
    );
    assert!(db.transfer(fetch(&chat, id, 4, true), 101).is_err());
    db.act(1, Block { code: identity(3) }).unwrap();
    assert!(db.transfer(linked(), 102).is_err());
    db.act(2, Block { code: identity(1) }).unwrap();
    assert!(db.transfer(fetch(&chat, id, 2, false), 103).is_err());
    db.act(1, chat.delete(id, 0)).unwrap();
    assert!(db.transfer(fetch(&chat, id, 1, false), 104).is_err());
    assert!(!exists(&db.0, "SELECT 1 FROM attachments", []).unwrap());
}

#[test]
fn replay_requires_identical_file_and_expiry_fails_closed_before_sweep() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    let data = b"hello";
    let request = upload(&chat, "notes.txt", data);
    for _ in 0..2 {
        db.transfer(publish(&request, data), 100).unwrap();
    }
    assert!(matches!(
        db.transfer(publish(&request, b"other"), 101),
        Err(GroupError::Conflict)
    ));
    let FileAction::Upload { body, nonce, .. } = &request.action else {
        panic!()
    };
    let plain = PostMessage {
        group_id: chat.group.clone(),
        channel_id: chat.id.clone(),
        nonce: nonce.clone(),
        body: body.clone(),
        reply_to: None,
    };
    assert_eq!(db.act(1, plain), Err(GroupError::Conflict));
    let messages = page(db.act(1, chat.history(None)).unwrap()).0;
    assert_eq!(messages.len(), 1);
    let id = &messages[0].id;
    let end = 100 + 7 * 86400;
    assert!(db.transfer(fetch(&chat, id, 1, true), 101).is_err());
    assert_eq!(
        db.transfer(fetch(&chat, id, 1, false), end - 1).unwrap().1,
        data
    );
    assert!(db.transfer(fetch(&chat, id, 1, false), end).is_err());
    assert_eq!(db.expire_files(end).unwrap(), 1);
    assert_eq!(db.expire_files(end).unwrap(), 0);
    assert!(matches!(
        page(db.act(1, chat.history(None)).unwrap()).0[0].attachment,
        Some(Attachment::Expired)
    ));
    assert!(db.transfer(publish(&request, data), end).is_err());
    db.configure_history(1).unwrap();
    db.act(1, chat.post("new")).unwrap();
    assert!(!exists(&db.0, "SELECT 1 FROM attachments", []).unwrap());
}

#[test]
fn quota_rejection_rolls_back_the_message_and_delete_frees_space() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    let bytes = vec![b'x'; MAX_FILE];
    for _ in 0..8 {
        db.transfer(publish(&upload(&chat, "file.txt", &bytes), &bytes), 100)
            .unwrap();
    }
    let request = upload(&chat, "one.txt", b"x");
    assert!(matches!(
        db.transfer(publish(&request, b"x"), 100),
        Err(GroupError::LimitReached)
    ));
    let messages = page(db.act(1, chat.history(None)).unwrap()).0;
    assert_eq!(messages.len(), 8);
    db.act(1, chat.delete(&messages[0].id, 0)).unwrap();
    db.transfer(publish(&request, b"x"), 100).unwrap();
}

#[test]
fn an_upload_can_use_the_space_of_the_history_it_pushes_out() {
    let mut db = Store::memory();
    db.configure_history(8).unwrap();
    let chat = Channel::create(&mut db);
    let bytes = vec![b'x'; MAX_FILE];
    for _ in 0..9 {
        db.transfer(publish(&upload(&chat, "file.txt", &bytes), &bytes), 100)
            .unwrap();
    }
    assert_eq!(page(db.act(1, chat.history(None)).unwrap()).0.len(), 8);
    // A refusal still leaves the older history alone.
    db.configure_history(9).unwrap();
    assert!(matches!(
        db.transfer(publish(&upload(&chat, "one.txt", b"x"), b"x"), 100),
        Err(GroupError::LimitReached)
    ));
    assert_eq!(page(db.act(1, chat.history(None)).unwrap()).0.len(), 8);
}

#[test]
fn valid_sqlite_snapshot_with_damaged_photo_or_preview_fails_content_verification() {
    use crate::groups::snapshot::{backup, verify_archive};
    let root = std::env::temp_dir().join(format!("clarity-{}", Uuid::new_v4()));
    std::fs::create_dir(&root).unwrap();
    let live = root.join("live.db");
    let mut db = Store::open(&live).unwrap();
    let chat = Channel::create(&mut db);
    let data = image(ImageFormat::Jpeg);
    let request = upload(&chat, "private.jpg", &data);
    db.transfer(publish(&request, &data), 100).unwrap();
    let archive = root.join("snapshot.db");
    let digest = backup(&live, &archive).unwrap();
    assert_eq!(verify_archive(&archive, &digest).unwrap(), digest);
    let png = |w, h| {
        let mut data = Cursor::new(vec![]);
        RgbImage::new(w, h)
            .write_to(&mut data, ImageFormat::Png)
            .unwrap();
        data.into_inner()
    };
    let swap = "UPDATE attachments SET preview=?1";
    // A different encoder's preview of the same photo is still sound.
    db.0.execute(swap, [png(384, 216)]).unwrap();
    std::fs::remove_file(&archive).unwrap();
    let digest = backup(&live, &archive).unwrap();
    assert_eq!(verify_archive(&archive, &digest).unwrap(), digest);
    db.0.execute(swap, [png(385, 216)]).unwrap();
    std::fs::remove_file(&archive).unwrap();
    let digest = backup(&live, &archive).unwrap();
    assert!(verify_archive(&archive, &digest).is_err());
    for (sql, reason) in [
        (
            "UPDATE attachments SET preview=NULL",
            "attachment preview mismatch",
        ),
        (
            "UPDATE attachments SET preview=x'00'",
            "attachment preview mismatch",
        ),
        (
            "UPDATE attachments SET payload=x'ffd8ff'",
            "invalid attachment content or name",
        ),
    ] {
        db.0.execute_batch(sql).unwrap();
        std::fs::remove_file(&archive).unwrap();
        let digest = backup(&live, &archive).unwrap();
        assert_eq!(
            verify_archive(&archive, &digest).unwrap_err().to_string(),
            reason
        );
    }
    drop(db);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn live_snapshot_restores_committed_history_permissions_and_file_bytes_on_clean_storage() {
    use crate::groups::snapshot::{backup, restore};
    let root = std::env::temp_dir().join(format!("clarity-{}", Uuid::new_v4()));
    std::fs::create_dir(&root).unwrap();
    let live = root.join("live.db");
    let archive = root.join("snapshot.db");
    let fresh = root.join("new");
    std::fs::create_dir(&fresh).unwrap();
    let restored = fresh.join("groups.sqlite3");
    let mut db = Store::open(&live).unwrap();
    db.0.execute_batch("PRAGMA wal_autocheckpoint=0").unwrap();
    let chat = Channel::create(&mut db);
    db.add(2, &chat.group);
    db.add(3, &chat.group);
    db.act(
        1,
        Ban {
            group_id: chat.group.clone(),
            code: identity(3),
        },
    )
    .unwrap();
    db.act(2, chat.post("before backup")).unwrap();
    let data = image(ImageFormat::Png);
    let request = upload(&chat, "game.png", &data);
    db.transfer(publish(&request, &data), 100).unwrap();
    let expected = db.groups(1);
    let history = db.act(2, chat.history(None)).unwrap();
    let (messages, _) = page(history.clone());
    assert_eq!(messages.len(), 2);
    let id = &messages.last().unwrap().id;
    let thumb = db.transfer(fetch(&chat, id, 2, true), 101).unwrap().1;
    assert!(root.join("live.db-wal").metadata().unwrap().len() > 0);

    // Leave a write transaction open on the original connection. Only
    // committed rows should appear, including the uncheckpointed image.
    let tx = db.0.transaction().unwrap();
    tx.execute("DELETE FROM attachments", []).unwrap();
    let digest = backup(&live, &archive).unwrap();
    tx.commit().unwrap();
    db.act(1, chat.post("after backup")).unwrap();
    drop(db);
    std::fs::remove_file(live).unwrap();

    assert_eq!(
        crate::groups::snapshot::verify_archive(&archive, &digest).unwrap(),
        digest
    );
    assert_eq!(restore(&archive, &restored, &digest).unwrap(), digest);
    let mut copy = Store::open(&restored).unwrap();
    assert_eq!(copy.groups(1), expected);
    assert_eq!(copy.act(2, chat.history(None)).unwrap(), history);
    assert_eq!(
        copy.transfer(fetch(&chat, id, 2, false), 101).unwrap().1,
        data
    );
    assert_eq!(
        copy.transfer(fetch(&chat, id, 2, true), 101).unwrap().1,
        thumb
    );
    for denied in [3, 4] {
        assert!(copy.act(denied, chat.history(None)).is_err());
        assert!(copy.transfer(fetch(&chat, id, denied, false), 101).is_err());
        assert!(copy.transfer(fetch(&chat, id, denied, true), 101).is_err());
    }
    copy.act(2, chat.post("fresh host")).unwrap();
    drop(copy);
    let mut reopened = Store::open(&restored).unwrap();
    let (history, _) = page(reopened.act(2, chat.history(None)).unwrap());
    assert_eq!(history.last().unwrap().body, "fresh host");
    drop(reopened);
    std::fs::remove_file(restored).unwrap();
    std::fs::remove_file(archive).unwrap();
    std::fs::remove_dir(fresh).unwrap();
    std::fs::remove_dir(root).unwrap();
}

#[test]
fn full_sqlite_file_rolls_back_attachment_and_accepts_retry_after_space_returns() {
    let path = std::env::temp_dir().join(format!("clarity-{}.db", Uuid::new_v4()));
    let mut db = Store::open(&path).unwrap();
    let chat = Channel::create(&mut db);
    db.add(2, &chat.group);
    db.act(2, chat.post("retained")).unwrap();
    let initial = db.act(2, chat.history(None)).unwrap();
    let bytes = vec![b'x'; 512 * 1024];
    let request = upload(&chat, "large.txt", &bytes);
    let pages: u32 =
        db.0.query_row("PRAGMA page_count", [], |row| row.get(0))
            .unwrap();
    db.0.pragma_update(None, "max_page_count", pages).unwrap();
    assert!(db.transfer(publish(&request, &bytes), 100).is_err());
    assert_eq!(db.act(2, chat.history(None)).unwrap(), initial);
    assert!(!exists(&db.0, "SELECT 1 FROM attachments", []).unwrap());
    db.0.pragma_update(None, "max_page_count", pages + 1024)
        .unwrap();
    db.transfer(publish(&request, &bytes), 100).unwrap();
    drop(db);
    let mut reopened = Store::open(&path).unwrap();
    let (history, _) = page(reopened.act(2, chat.history(None)).unwrap());
    assert_eq!(history.len(), 2);
    assert_eq!(
        reopened
            .transfer(fetch(&chat, &history[1].id, 2, false), 101)
            .unwrap()
            .1,
        bytes
    );
    drop(reopened);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn longer_messages_preserve_v16_files_mentions_reactions_and_sequence() {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
    for migration in &MIGRATIONS[..16] {
        conn.execute_batch(migration).unwrap();
    }
    let mut db = Store(conn, 1000);
    let chat = Channel::create(&mut db);
    db.add(2, &chat.group);
    let data = b"hello";
    let mut request = upload(&chat, "note.txt", data);
    if let FileAction::Upload { body, .. } = &mut request.action {
        *body = format!("@{}", identity(2));
    }
    db.transfer(publish(&request, data), 100).unwrap();
    let id = page(db.act(1, chat.history(None)).unwrap()).0.remove(0).id;
    db.act(2, chat.react(&id, clarity_protocol::Reaction::Love, true))
        .unwrap();
    let before = db.act(2, chat.history(None)).unwrap();
    db.0.execute_batch("UPDATE sqlite_sequence SET seq=42 WHERE name='channel_messages'")
        .unwrap();
    let tx = db.0.transaction().unwrap();
    tx.execute_batch(MIGRATIONS[16]).unwrap();
    tx.commit().unwrap();
    assert_eq!(before, db.act(2, chat.history(None)).unwrap());
    assert!(exists(&db.0, "SELECT 1 FROM mentions", []).unwrap());
    assert!(exists(&db.0, "SELECT 1 FROM reactions", []).unwrap());
    assert_eq!(
        db.transfer(fetch(&chat, &id, 2, false), 101).unwrap().1,
        data
    );
    db.act(1, chat.post(&"x".repeat(3072))).unwrap();
    assert!(
        exists(
            &db.0,
            "SELECT 1 FROM channel_messages WHERE sequence=43",
            []
        )
        .unwrap()
    );
}
