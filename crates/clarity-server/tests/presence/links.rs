//! Codes for devices and the preview of an invitation over real sockets. The
//! unit tests cover every state of a code.
use super::*;
use clarity_protocol::{ApiError, DeviceLink, ErrorCode, InvitationPreview, links};
use reqwest::{Response, StatusCode};

fn redeem(code: &str, name: &str) -> Cmd {
    Cmd::RedeemDeviceLink {
        code: code.into(),
        name: Some(name.into()),
    }
}

fn linked_to(who: &Identity, name: Option<&str>) -> Result<GroupReply, GroupError> {
    Ok(GroupReply::DeviceLinked {
        public_key: who.public_key_b64(),
        name: name.map(str::to_owned),
    })
}

async fn create(owner: &mut ClientWebSocket) -> String {
    let create = Cmd::Create {
        name: "Weekend crew".into(),
    };
    run(owner, create).await.unwrap();
    list(owner).await.pop().unwrap().id
}

async fn issue(owner: &mut ClientWebSocket) -> String {
    issue_as(owner, None).await
}

/// A new code, which the list of devices knows from then on.
async fn issue_as(socket: &mut ClientWebSocket, account: Option<String>) -> String {
    let reply = run_as(socket, Cmd::IssueDeviceLink, account.clone()).await;
    let Ok(GroupReply::DeviceLinkIssued { id, code, seconds }) = reply else {
        panic!()
    };
    assert_eq!(links::device_code(&code).as_ref(), Some(&code));
    assert_eq!(seconds, 600);
    let waiting = DeviceLink { id, used_by: None };
    assert_eq!(link_as(socket, account).await, Some(waiting));
    code
}

/// What the list of devices says about the last code.
async fn link(owner: &mut ClientWebSocket) -> Option<DeviceLink> {
    link_as(owner, None).await
}

async fn link_as(socket: &mut ClientWebSocket, account: Option<String>) -> Option<DeviceLink> {
    match run_as(socket, Cmd::ListDevices, account).await {
        Ok(GroupReply::Devices { link, .. }) => link,
        _ => panic!(),
    }
}

/// Gives somebody an invitation, who then joins with it.
async fn join(owner: &mut ClientWebSocket, group: &str, guest: &mut ClientWebSocket) {
    let token = invite(owner, group).await;
    run(guest, Cmd::Redeem { token }).await.unwrap();
}

async fn invite(owner: &mut ClientWebSocket, group: &str) -> String {
    let invite = Cmd::CreateInvite {
        group_id: group.into(),
        ttl_seconds: 3600,
    };
    let GroupReply::InviteCreated { token, .. } = run(owner, invite).await.unwrap() else {
        panic!()
    };
    token
}

/// The names of the linked devices, in no particular order.
async fn devices(owner: &mut ClientWebSocket) -> Vec<String> {
    let reply = run(owner, Cmd::ListDevices).await.unwrap();
    let GroupReply::Devices {
        public_keys, names, ..
    } = reply
    else {
        panic!()
    };
    let names: Vec<_> = names.unwrap().into_iter().map(|n| n.name).collect();
    assert_eq!(names.len(), public_keys.len());
    names
}

async fn stop(server: TestServer, state: AppState) {
    state.lifecycle.stop();
    state.shutdown_presence().await;
    drop(server);
}

#[tokio::test]
async fn a_device_links_itself_with_a_code_even_if_the_answer_got_lost() {
    let [owner, phone, stranger] = std::array::from_fn(|_| Identity::new());
    let (server, state) = start(":memory:".as_ref(), &owner).await;
    let mut primary = login(&server, &owner).await;
    let group = create(&mut primary).await;
    let name = Cmd::SetProfile {
        name: "Mara".into(),
    };
    run(&mut primary, name).await.unwrap();
    let code = issue(&mut primary).await;

    // The phone hangs up before it can read the answer.
    let mut lost = login(&server, &phone).await;
    let request = GroupRequest {
        acting_for: None,
        request_id: 1,
        command: redeem(&code, "Pixel 9, Chrome"),
    };
    send(&mut lost, serde_json::to_value(request).unwrap()).await;
    let arrived = async {
        while devices(&mut primary).await != ["Pixel 9, Chrome"] {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    };
    let wait = std::time::Duration::from_secs(5);
    tokio::time::timeout(wait, arrived).await.unwrap();
    drop(lost);

    let mut second = login(&server, &phone).await;
    let typed = links::shown_device_code(&code).to_lowercase();
    let answer = run(&mut second, redeem(&typed, "Pixel 9, Chrome")).await;
    assert_eq!(answer, linked_to(&owner, Some("Mara")));
    let mut other = login(&server, &stranger).await;
    let refused = run(&mut other, redeem(&code, "Mine")).await;
    assert_eq!(refused, Err(GroupError::InvalidInvite));

    let account = Some(owner.public_key_b64());
    let reply = run_as(&mut second, Cmd::List, account.clone()).await;
    let Ok(GroupReply::Snapshot { groups }) = reply else {
        panic!()
    };
    assert_eq!(groups[0].id, group);

    // Its owner removes it. The code it still has does not bring it back.
    let remove = Cmd::RevokeDevice {
        public_key: phone.public_key_b64(),
    };
    run(&mut primary, remove).await.unwrap();
    let again = run(&mut second, redeem(&code, "Pixel 9, Chrome")).await;
    assert_eq!(again, Err(GroupError::InvalidInvite));
    assert!(devices(&mut primary).await.is_empty());
    let reply = run_as(&mut second, Cmd::List, account).await;
    assert_eq!(reply, Err(GroupError::Forbidden));
    stop(server, state).await;
}

#[tokio::test]
async fn the_list_says_that_a_code_was_used_even_if_the_device_was_there_before() {
    let [owner, phone, tablet] = std::array::from_fn(|_| Identity::new());
    let (server, state) = start(":memory:".as_ref(), &owner).await;
    let mut primary = login(&server, &owner).await;
    create(&mut primary).await;
    assert_eq!(link(&mut primary).await, None);
    let mut second = login(&server, &phone).await;
    let by_phone = Some(phone.public_key_b64());
    // The second time the keys and the names stay the same.
    for _ in 0..2 {
        let code = issue(&mut primary).await;
        let id = link(&mut primary).await.unwrap().id;
        run(&mut second, redeem(&code, "Phone")).await.unwrap();
        assert_eq!(devices(&mut primary).await, ["Phone"]);
        let used_by = by_phone.clone();
        assert_eq!(link(&mut primary).await, Some(DeviceLink { id, used_by }));
    }
    // Only the device that makes the codes is told.
    let account = Some(owner.public_key_b64());
    let asked = run_as(&mut second, Cmd::ListDevices, account).await;
    assert_eq!(asked, Err(GroupError::Forbidden));
    // Every list says it, also the one after a change.
    let by_key = Cmd::LinkDevice {
        public_key: tablet.public_key_b64(),
    };
    let remove = |who: &Identity| Cmd::RevokeDevice {
        public_key: who.public_key_b64(),
    };
    for (change, used_by) in [
        (by_key, by_phone.clone()),
        (remove(&tablet), by_phone),
        // Its code goes with the device.
        (remove(&phone), None),
    ] {
        let reply = run(&mut primary, change).await;
        let Ok(GroupReply::Devices { link, .. }) = reply else {
            panic!()
        };
        assert_eq!(link.and_then(|link| link.used_by), used_by);
    }
    assert_eq!(link(&mut primary).await, None);
    stop(server, state).await;
}

#[tokio::test]
async fn a_code_stays_dead_when_whoever_made_it_gets_access_back() {
    let [owner, friend, phone, laptop] = std::array::from_fn(|_| Identity::new());
    let (server, state) = start(":memory:".as_ref(), &owner).await;
    let mut admin = login(&server, &owner).await;
    let mut member = login(&server, &friend).await;
    let mut device = login(&server, &phone).await;
    let home = create(&mut admin).await;
    for way in ["kick", "ban", "delete", "leave", "end", "erase"] {
        // The way back is there already, so nothing happens in between.
        let token = invite(&mut admin, &home).await;
        let group_id = create(&mut admin).await;
        join(&mut admin, &group_id, &mut member).await;
        let dead = issue(&mut member).await;
        let code = friend.code();
        let (who, out) = match way {
            "kick" => (&mut admin, Cmd::Kick { group_id, code }),
            "ban" => (&mut admin, Cmd::Ban { group_id, code }),
            "delete" => (&mut admin, Cmd::Delete { group_id }),
            "leave" => (&mut member, Cmd::Leave { group_id }),
            _ => {
                let ask = Cmd::RequestDirect {
                    group_id: group_id.clone(),
                    code,
                };
                run(&mut admin, ask).await.unwrap();
                let id = list(&mut member).await.pop().unwrap().id;
                let accept = Cmd::AcceptDirect { id: id.clone() };
                run(&mut member, accept).await.unwrap();
                run(&mut member, Cmd::Leave { group_id }).await.unwrap();
                let mut out = Cmd::EndDirect { id: id.clone() };
                if way == "erase" {
                    run(&mut admin, out).await.unwrap();
                    out = Cmd::EraseArchive { id };
                }
                // One conversation or its archive is enough to keep the code.
                assert!(link(&mut member).await.is_some());
                (&mut member, out)
            }
        };
        run(who, out).await.unwrap();
        run(&mut member, Cmd::Redeem { token }).await.unwrap();
        let answer = run(&mut device, redeem(&dead, "Phone")).await;
        assert_eq!(answer, Err(GroupError::InvalidInvite), "{way}");
        assert_eq!(link(&mut member).await, None, "{way}");
        let group_id = home.clone();
        run(&mut member, Cmd::Leave { group_id }).await.unwrap();
    }

    // A recovery gives the account to another device, but not its code.
    join(&mut admin, &home, &mut member).await;
    let dead = issue(&mut member).await;
    let reply = run(&mut member, Cmd::IssueRecovery).await;
    let Ok(GroupReply::RecoveryIssued { token }) = reply else {
        panic!()
    };
    let mut successor = login(&server, &laptop).await;
    run(&mut successor, Cmd::Recover { token }).await.unwrap();
    let answer = run(&mut device, redeem(&dead, "Phone")).await;
    assert_eq!(answer, Err(GroupError::InvalidInvite));
    let account = Some(friend.public_key_b64());
    let code = issue_as(&mut successor, account).await;
    let answer = run(&mut device, redeem(&code, "Phone")).await;
    assert_eq!(answer, linked_to(&friend, None));
    stop(server, state).await;
}

#[tokio::test]
async fn a_restart_forgets_codes_and_keeps_devices_with_their_names() {
    let path = std::env::temp_dir().join(format!("clarity-{}.sqlite3", uuid::Uuid::new_v4()));
    let [owner, phone, tablet] = std::array::from_fn(|_| Identity::new());
    let (server, state) = start(&path, &owner).await;
    let mut primary = login(&server, &owner).await;
    create(&mut primary).await;
    let used = issue(&mut primary).await;
    let mut second = login(&server, &phone).await;
    let answer = run(&mut second, redeem(&used, "Phone")).await;
    assert_eq!(answer, linked_to(&owner, None));
    let open = issue(&mut primary).await;
    drop((primary, second));
    stop(server, state).await;

    let (server, state) = start(&path, &owner).await;
    let mut primary = login(&server, &owner).await;
    assert_eq!(devices(&mut primary).await, ["Phone"]);
    assert_eq!(link(&mut primary).await, None);
    let mut second = login(&server, &phone).await;
    let mut third = login(&server, &tablet).await;
    for (socket, code) in [(&mut second, &used), (&mut third, &open)] {
        let forgotten = run(socket, redeem(code, "Tablet")).await;
        assert_eq!(forgotten, Err(GroupError::InvalidInvite));
    }
    // The device that never saw its answer needs a new code, not a new place.
    let code = issue(&mut primary).await;
    let answer = run(&mut second, redeem(&code, "Mara's phone")).await;
    assert_eq!(answer, linked_to(&owner, None));
    assert_eq!(devices(&mut primary).await, ["Mara's phone"]);
    drop((primary, second, third));
    stop(server, state).await;
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
async fn guesses_at_device_codes_and_recovery_codes_share_one_limit() {
    let [owner, phone] = std::array::from_fn(|_| Identity::new());
    let (server, state) = start_configured(":memory:".as_ref(), &owner, |config| {
        config.auth_rate_limit = 3;
    })
    .await;
    let mut primary = login(&server, &owner).await;
    create(&mut primary).await;
    let code = issue(&mut primary).await;
    let mut second = login(&server, &phone).await;
    let recover = Cmd::Recover {
        token: "0".repeat(64),
    };
    for (guess, error) in [
        (redeem("23456789AB", ""), GroupError::InvalidInvite),
        (recover.clone(), GroupError::Forbidden),
        (redeem("23456789AC", ""), GroupError::InvalidInvite),
        // Even the right code has to wait now, on a new connection too.
        (redeem(&code, ""), GroupError::RateLimited),
        (recover, GroupError::RateLimited),
    ] {
        assert_eq!(run(&mut second, guess).await, Err(error));
    }
    let mut again = login(&server, &phone).await;
    let limited = run(&mut again, redeem(&code, "")).await;
    assert_eq!(limited, Err(GroupError::RateLimited));
    // Everything else goes on, new codes included.
    assert!(list(&mut again).await.is_empty());
    issue(&mut primary).await;
    stop(server, state).await;
}

#[tokio::test]
async fn every_answer_says_that_this_server_knows_links_but_a_push_does_not() {
    let owner = Identity::new();
    let (server, state) = start(":memory:".as_ref(), &owner).await;
    let query = "?watch=roster&archives=1";
    let mut watching = hello_with_query(&server, &owner, IDENTITY_CONTEXT_GROUPS, query).await;
    assert!(matches!(
        recv(&mut watching).await,
        PresenceServerMessage::Ready { .. }
    ));
    let list = serde_json::json!({"requestId":7, "command":{"type":"list"}});
    send(&mut watching, list).await;
    let refused = serde_json::json!({"requestId":8, "command":{"type":"listDevices"}});
    send(&mut watching, refused).await;
    for (request_id, links) in [(7, Some(true)), (8, Some(true)), (0, None)] {
        if request_id == 0 {
            // A push from another socket can arrive between the two answers.
            // Trigger it only once both answers have been checked.
            create(&mut login(&server, &owner).await).await;
        }
        let text = profiles::next_text(&mut watching).await.unwrap();
        let response: GroupResponse = serde_json::from_str(&text).unwrap();
        assert_eq!((response.request_id, response.links), (request_id, links));
    }
    stop(server, state).await;
}

/// Asks where a code leads, from the page of this server.
async fn preview(server: &TestServer, body: impl Into<reqwest::Body>) -> Response {
    preview_from(server, Some(&server.base_url), body).await
}

async fn preview_from(
    server: &TestServer,
    origin: Option<&str>,
    body: impl Into<reqwest::Body>,
) -> Response {
    let mut request = reqwest::Client::new()
        .post(format!("{}/api/v1/groups/invitation", server.base_url))
        .header("content-type", "application/json")
        .body(body);
    if let Some(origin) = origin {
        request = request.header("origin", origin);
    }
    let response = request.send().await.unwrap();
    assert_eq!(response.headers()["cache-control"], "no-store");
    response
}

async fn shown(server: &TestServer, code: &str) -> InvitationPreview {
    let body = serde_json::json!({ "code": code }).to_string();
    let response = preview(server, body).await;
    assert_eq!(response.status(), StatusCode::OK);
    response.json().await.unwrap()
}

/// What the error says, without the number that every answer has.
async fn refusal(response: Response) -> (StatusCode, ErrorCode, String) {
    let status = response.status();
    let error: ApiError = response.json().await.unwrap();
    (status, error.code, error.message)
}

#[tokio::test]
async fn an_invitation_shows_where_it_leads_until_it_ends_for_any_reason() {
    let path = std::env::temp_dir().join(format!("clarity-{}.sqlite3", uuid::Uuid::new_v4()));
    let [owner, friend, guest] = std::array::from_fn(|_| Identity::new());
    let (server, state) = start(&path, &owner).await;
    let mut admin = login(&server, &owner).await;
    let group = create(&mut admin).await;
    let code = invite(&mut admin, &group).await;
    let mut expected = InvitationPreview {
        id: group.clone(),
        group: "Weekend crew".into(),
        members: 1,
        full: false,
        from: None,
    };
    assert_eq!(shown(&server, &code).await, expected);
    let mut second = login(&server, &friend).await;
    join(&mut admin, &group, &mut second).await;
    let name = Cmd::SetProfile {
        name: "Mara".into(),
    };
    run(&mut admin, name).await.unwrap();
    expected.members = 2;
    expected.from = Some("Mara".into());
    // Looking is not using, and a phone starts a word with a capital.
    for typed in [&code, &format!(" {}\n", code.to_uppercase())] {
        assert_eq!(shown(&server, typed).await, expected);
    }

    let used = invite(&mut admin, &group).await;
    let mut third = login(&server, &guest).await;
    let join = Cmd::Redeem {
        token: used.clone(),
    };
    run(&mut third, join).await.unwrap();
    let revoked = invite(&mut admin, &group).await;
    let invites = &list(&mut admin).await[0].invites;
    let revoke = Cmd::RevokeInvite {
        group_id: group.clone(),
        invite_id: invites.last().unwrap().id.clone(),
    };
    run(&mut admin, revoke).await.unwrap();
    // Somebody who may not invite any more cannot vouch for a link either.
    let role = |role| Cmd::SetRole {
        group_id: group.clone(),
        code: friend.code(),
        role,
    };
    use clarity_protocol::GroupRole::{Member, Moderator};
    run(&mut admin, role(Moderator)).await.unwrap();
    let demoted = invite(&mut second, &group).await;
    assert_eq!(shown(&server, &demoted).await.from, None);
    run(&mut admin, role(Member)).await.unwrap();
    let expired = invite(&mut admin, &group).await;
    let db = rusqlite::Connection::open(&path).unwrap();
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let query = "UPDATE invites SET expires_at=?1 WHERE rowid=(SELECT max(rowid) FROM invites)";
    assert_eq!(db.execute(query, [now]).unwrap(), 1);
    drop(db);

    let unknown = "0".repeat(32);
    let device = issue(&mut admin).await;
    let huge = "0".repeat(200);
    for ended in [
        &used, &revoked, &demoted, &expired, &unknown, &device, "", "\u{0}", &huge,
    ] {
        let body = serde_json::json!({ "code": ended }).to_string();
        let answer = refusal(preview(&server, body).await).await;
        let message = "This invitation does not work.".to_owned();
        assert_eq!(
            answer,
            (
                StatusCode::NOT_FOUND,
                ErrorCode::InvitationNotFound,
                message
            )
        );
    }
    expected.members = 3;
    assert_eq!(shown(&server, &code).await, expected);
    drop((admin, second, third));
    stop(server, state).await;
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
async fn the_preview_takes_only_small_requests_from_its_own_pages_and_not_too_many() {
    let owner = Identity::new();
    let (server, state) = start_configured(":memory:".as_ref(), &owner, |config| {
        config.auth_rate_limit = 8;
    })
    .await;
    let mut admin = login(&server, &owner).await;
    let group = create(&mut admin).await;
    let code = invite(&mut admin, &group).await;
    let body = format!(r#"{{"code":"{code}"}}"#);
    for origin in [None, Some("https://elsewhere.example")] {
        let answer = refusal(preview_from(&server, origin, body.clone()).await).await;
        assert_eq!(
            (answer.0, answer.1),
            (StatusCode::FORBIDDEN, ErrorCode::OriginRejected)
        );
    }
    for malformed in [
        String::new(),
        "{}".into(),
        "[]".into(),
        r#"{"code":7}"#.into(),
        format!(r#"{{"code":"{code}","name":"Mara"}}"#),
        format!(r#"{{"code":"{code}{}"}}"#, " ".repeat(256)),
    ] {
        let answer = refusal(preview(&server, malformed).await).await;
        assert_eq!(
            (answer.0, answer.1),
            (StatusCode::BAD_REQUEST, ErrorCode::InvalidMessage)
        );
    }
    // Eight were allowed, and a refused origin does not count.
    for _ in 0..2 {
        assert_eq!(
            preview(&server, body.clone()).await.status(),
            StatusCode::OK
        );
    }
    let answer = refusal(preview(&server, body.clone()).await).await;
    assert_eq!(
        (answer.0, answer.1),
        (StatusCode::TOO_MANY_REQUESTS, ErrorCode::RateLimited)
    );
    // Whoever looked too often can still use what they have.
    let guest = Identity::new();
    let token = code.clone();
    let mut visitor = login(&server, &guest).await;
    run(&mut visitor, Cmd::Redeem { token }).await.unwrap();
    let wrong = run(&mut visitor, redeem("23456789AB", "")).await;
    assert_eq!(wrong, Err(GroupError::InvalidInvite));
    stop(server, state).await;
}

#[tokio::test]
async fn an_answer_about_an_invitation_never_hides_that_the_server_is_the_problem() {
    let path = std::env::temp_dir().join(format!("clarity-{}.sqlite3", uuid::Uuid::new_v4()));
    let (server, state) = start(&path, &Identity::new()).await;
    let body = format!(r#"{{"code":"{}"}}"#, "0".repeat(32));
    let unavailable = (StatusCode::SERVICE_UNAVAILABLE, ErrorCode::Internal);
    // First nobody can read the database, then nobody is there to ask it.
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch("ALTER TABLE invites RENAME TO unreadable")
        .unwrap();
    drop(db);
    let answer = refusal(preview(&server, body.clone()).await).await;
    assert_eq!((answer.0, answer.1), unavailable);
    state.shutdown_presence().await;
    let answer = refusal(preview(&server, body.clone()).await).await;
    assert_eq!((answer.0, answer.1), unavailable);
    std::fs::remove_file(path).unwrap();
    // Without groups there is no such request, as on an older server.
    let without = spawn_server().await;
    let answer = refusal(preview(&without, body).await).await;
    assert_eq!(
        (answer.0, answer.1),
        (StatusCode::NOT_FOUND, ErrorCode::InvalidMessage)
    );
}

/// The program as an operator runs it. It ends with the test.
struct Program(std::process::Child);

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[tokio::test]
async fn the_most_talkative_log_has_no_codes_and_no_names() {
    let root = std::env::temp_dir().join(format!("clarity-log-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&root).unwrap();
    let written = root.join("log.txt");
    let output = std::fs::File::create(&written).unwrap();
    let [owner, phone] = std::array::from_fn(|_| Identity::new());
    let free = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = free.local_addr().unwrap().to_string();
    drop(free);
    let server = TestServer {
        base_url: format!("http://{address}"),
        task: tokio::spawn(async {}),
    };
    let program = std::process::Command::new(env!("CARGO_BIN_EXE_clarity-server"))
        .env("LOG_LEVEL", "trace")
        .env("APP_ENV", "development")
        .env("APP_BIND_ADDRESS", address)
        .env("PUBLIC_BASE_URL", &server.base_url)
        .env("ALLOWED_ORIGINS", &server.base_url)
        .env("GROUPS_DB_PATH", root.join("groups.db"))
        .env("GROUPS_CREATOR_KEY", owner.public_key_b64())
        .stdout(output.try_clone().unwrap())
        .stderr(output)
        .spawn()
        .unwrap();
    let program = Program(program);
    let ready = async {
        while reqwest::get(format!("{}/readyz", server.base_url))
            .await
            .is_err()
        {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    };
    let wait = std::time::Duration::from_secs(20);
    tokio::time::timeout(wait, ready).await.unwrap();

    let mut primary = login(&server, &owner).await;
    let group = create(&mut primary).await;
    let invitation = invite(&mut primary, &group).await;
    shown(&server, &invitation).await;
    let unknown = "abad1dea".repeat(4);
    let body = serde_json::json!({ "code": unknown }).to_string();
    let answer = refusal(preview(&server, body).await).await;
    assert_eq!(answer.1, ErrorCode::InvitationNotFound);
    let code = issue(&mut primary).await;
    let mut second = login(&server, &phone).await;
    let answer = run(&mut second, redeem(&code, "Pixel 9, Chrome")).await;
    assert_eq!(answer, linked_to(&owner, None));
    let guess = run(&mut second, redeem("BADBADBADB", "Pixel 9, Chrome")).await;
    assert_eq!(guess, Err(GroupError::InvalidInvite));
    drop(program);

    let log = std::fs::read_to_string(&written).unwrap();
    assert!(log.contains("TRACE"), "the log says nothing at all");
    let secrets = [&invitation, &unknown, &code, "BADBADBADB"];
    for secret in secrets.into_iter().chain(["Weekend crew", "Pixel 9"]) {
        let hex: String = secret.bytes().map(|b| format!("{b:02x}")).collect();
        for form in [secret, &hex] {
            let line = log.lines().find(|line| line.contains(form));
            assert_eq!(line, None, "{secret}");
        }
    }
    std::fs::remove_dir_all(root).unwrap();
}
