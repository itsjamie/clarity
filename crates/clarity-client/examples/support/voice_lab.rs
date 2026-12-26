//! Disposable Chromium interoperability peer. Loopback, stdin invitation,
//! fresh in-memory identity and discarded output. The caller owns the
//! optional interactive fixture. The standard peer has no capture access.
use clarity_client::{
    presence::{FILE_CAPTION, PresenceConfig, group_command},
    voice::*,
};
use clarity_protocol::{ChannelKind, GroupCommand, GroupReply};
use std::{net::Ipv4Addr, sync::Arc};
use tokio::{
    io::{AsyncBufReadExt, BufReader, copy_bidirectional},
    net::{TcpListener, TcpStream},
    task::JoinSet,
};

pub async fn run(pick: impl AsyncFn() -> VoiceCommand) {
    let port = std::env::var("CLARITY_TEST_SERVER_PORT")
        .unwrap()
        .parse::<u16>()
        .unwrap();
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let token = lines.next_line().await.unwrap().unwrap();
    let identity = clarity_identity::Identity::create("Test", "native").unwrap();
    let config = || {
        let signer = identity.clone();
        PresenceConfig {
            url: format!("ws://127.0.0.1:{port}/api/v1/groups"),
            origin: format!("http://127.0.0.1:{port}"),
            public_key: identity.public_key().to_vec(),
            sign: Arc::new(move |data| signer.sign(data)),
        }
    };
    let GroupReply::Snapshot { groups } = group_command(config(), GroupCommand::Redeem { token })
        .await
        .expect("invite redemption")
    else {
        panic!("expected group")
    };
    let group = groups.first().unwrap();
    let test_post = if std::env::var_os("CLARITY_TEST_CHANNEL").is_some() {
        let text = group
            .channels
            .iter()
            .find(|c| c.kind == ChannelKind::Text && c.name == "general")
            .expect("general channel");
        let history = GroupCommand::History {
            group_id: group.id.clone(),
            channel_id: text.id.clone(),
            before: None,
        };
        let GroupReply::Messages { messages, .. } =
            group_command(config(), history).await.expect("history")
        else {
            panic!("expected history")
        };
        assert!(matches!(messages.as_slice(), [message] if message.body == "Browser ready"));
        group_command(
            config(),
            GroupCommand::RequestDirect {
                group_id: group.id.clone(),
                code: messages[0].author.clone(),
            },
        )
        .await
        .expect("request direct chat");
        let nonce = uuid::Uuid::new_v4().to_string();
        let post = GroupCommand::PostMessage {
            reply_to: None,
            group_id: group.id.clone(),
            channel_id: text.id.clone(),
            nonce: nonce.clone(),
            body: "Native ready".into(),
        };
        let result = group_command(config(), post).await.expect("post");
        let GroupReply::Messages {
            ack: Some(id),
            messages,
            ..
        } = result
        else {
            panic!("expected posted message")
        };
        assert_eq!(id, nonce);
        let posted = messages.last().unwrap();
        assert_eq!(posted.revision, Some(0));
        Some((text.id.clone(), posted.id.clone()))
    } else {
        None
    };
    let voice = group
        .channels
        .iter()
        .find(|c| c.kind == ChannelKind::Voice && c.name == "Lounge")
        .unwrap();
    // Keep the original Origin. Playwright also authorizes the forwarder's
    // loopback authority for the native Groups challenge. Never inspect or
    // log the forwarded bytes, which include admission credentials.
    let mut connections = JoinSet::new();
    let mut voice_config = config();
    // The two-desktop case needs neither a forced disconnect nor a shared
    // listening port. Connect both clients straight to the loopback server.
    let listener = if std::env::var_os("CLARITY_TEST_NATIVE_PAIR").is_some() {
        None
    } else {
        let forward_port = port.checked_add(1).expect("lab port");
        voice_config.url = format!("ws://127.0.0.1:{forward_port}/api/v1/groups");
        Some(
            TcpListener::bind((Ipv4Addr::LOCALHOST, forward_port))
                .await
                .expect("bind lab forwarder"),
        )
    };
    let processing = VoiceProcessing::available();
    let mut line = VoiceLine::default();
    line.prefer_server(std::env::var_os("CLARITY_VOICE_RELAY").is_some());
    let mut connect = |channel: &str, previous| {
        VoiceCall::join_on(
            (&tokio::runtime::Handle::current(), &mut line),
            voice_config.clone(),
            None,
            (group.id.clone(), channel.to_owned()),
            (VoiceInput::Test(processing), VoiceOutput::Test),
            previous,
            || {},
        )
    };
    let mut call = connect(&voice.id, None);
    let mut peers: Vec<VoicePeer> = vec![];
    let mut held = None;
    let mut display = tokio::time::interval(std::time::Duration::from_millis(100));
    loop {
        tokio::select! {
            _=display.tick()=>{
                for peer in &peers {
                    if let RemoteScreen::Watching{frames,paused:false,..} = &peer.screen
                        && let Some(frame)=frames.take() {
                        let mid = (frame.height as usize / 2 * frame.width as usize + frame.width as usize / 2) * 4;
                        let pixel = &frame.data[mid..mid+3];
                        if pixel[0]>180 && pixel[2]<60 {println!("Red frame");}
                        if pixel[1]>180 && pixel[0]<60 {println!("Green frame {}x{}",frame.width,frame.height);}
                        if pixel[2]>180 && pixel[0]<60 {println!("Blue frame {}x{}",frame.width,frame.height);}
                    }
                }
            }
            accepted=async { listener.as_ref().unwrap().accept().await }, if listener.is_some()=>{
                let (mut peer, _) = accepted.expect("accept local socket");
                connections.spawn(async move {
                    if let Ok(mut server) = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await {
                        let _ = copy_bidirectional(&mut peer, &mut server).await;
                    }
                });
            }
            _=connections.join_next(), if !connections.is_empty()=>{}
            line=lines.next_line()=>match line.unwrap().as_deref(){
                Some("rejoin")=>{
                    drop(held.take());
                    peers.clear();
                    drop(call);
                    call = connect(&voice.id, None);
                    println!("Rejoining");
                }
                Some(name @ ("Study" | "Lounge"))=>{
                    let target = group.channels.iter().find(|c| c.kind == ChannelKind::Voice && c.name == name).unwrap();
                    drop(held.take());
                    peers.clear();
                    call = connect(&target.id,Some(call));
                    println!("Switching");
                }
                Some("files")=>{
                    Box::pin(check_files(config(), &group.id, &test_post.as_ref().unwrap().0)).await;
                    println!("Files exchanged");
                }
                Some("archive")=>{
                    check_archive(config()).await;
                    println!("Archive cleared");
                }
                Some("direct")=>{
                    let GroupReply::Snapshot{groups}=group_command(config(),GroupCommand::List).await.unwrap() else {panic!("snapshot")};
                    let dm=groups.iter().find(|g| g.direct.is_some()).expect("direct conversation");
                    let [channel]=dm.channels.as_slice() else {panic!("expected one active channel")};
                    assert_eq!(channel.mentions, Some(1));
                    let history=GroupCommand::History{group_id:dm.id.clone(),channel_id:channel.id.clone(),before:None};
                    let GroupReply::Messages{messages,..}=group_command(config(),history).await.unwrap() else {panic!("history")};
                    let [original]=messages.as_slice() else {panic!("expected one DM")};
                    assert!(matches!(original.reactions.as_deref(),Some([count]) if count.reaction==clarity_protocol::Reaction::Celebrate && count.count==1 && !count.mine));
                    let target=clarity_protocol::ReplyTarget{id:original.id.clone(),revision:original.revision.unwrap()};
                    let reply=format!("Private native reply @{}",dm.direct.as_ref().unwrap().peer);
                    let response=group_command(config(),GroupCommand::PostMessage {
                        reply_to: Some(target),
                        group_id:dm.id.clone(), channel_id:channel.id.clone(),
                        nonce:uuid::Uuid::new_v4().to_string(), body:reply.clone()
                    }).await.expect("send direct");
                    assert!(matches!(response, GroupReply::Messages{messages,..} if matches!(messages.as_slice(),[first,last] if first.body.starts_with("Private browser note @") && first.mentioned==Some(true) && last.body==reply && last.mentioned==Some(false) && matches!(&last.reply,Some(clarity_protocol::ReplyPreview::Visible{excerpt,..}) if excerpt==first.body.trim()))));
                }
                Some(action @ ("edit" | "delete"))=>{
                    let (channel_id,message_id)=test_post.clone().expect("channel fixture");
                    let group_id=group.id.clone();
                    let command=if action=="edit" {
                        GroupCommand::EditMessage {group_id,channel_id,message_id,revision:0,body:"Native updated".into()}
                    } else {
                        GroupCommand::DeleteMessage {group_id,channel_id,message_id,revision:1}
                    };
                    let reply=group_command(config(),command).await.expect("change");
                    let GroupReply::Messages{messages,ack:None,..}=reply else {panic!("expected changed history")};
                    if action=="edit" {
                        assert!(matches!(messages.as_slice(),[_,last] if last.revision==Some(1) && last.body=="Native updated"));
                    } else {
                        assert!(matches!(messages.as_slice(),[first] if first.body=="Browser ready"));
                    }
                }
                Some("disconnect")=>connections.shutdown().await,
                Some("tap")=>{
                    let (release, press) = voice_press();
                    drop(release);
                    assert!(call.send(VoiceCommand::Hold(press)));
                }
                Some("hold")=>{
                    let (release,press)=voice_press();
                    held=Some(release);
                    assert!(call.send(VoiceCommand::Hold(press)));
                }
                Some("release")=>drop(held.take().expect("active key")),
                Some("picker")=>assert!(call.send(pick().await)),
                Some(action @ ("share"|"motion"|"sound"))=>assert!(call.send(VoiceCommand::Share {
                    source:Box::new(clarity_client::SourceConfig::Synthetic(clarity_client::SyntheticSource{
                        width:640,height:360,frame_rate:15
                    })),motion:action=="motion",
                    encoding:if action=="share" {ScreenEncoding::Vp8} else {ScreenEncoding::Auto},
                    audio:if action=="sound" {ShareAudio::TestTone} else {ShareAudio::Off}
                })),
                Some("pause-screen")=>assert!(call.send(VoiceCommand::PauseShare(true))),
                Some("resume-screen")=>assert!(call.send(VoiceCommand::PauseShare(false))),
                Some("stop-screen")=>assert!(call.send(VoiceCommand::StopShare)),
                Some("speak")=>assert!(call.send(VoiceCommand::Unmute)),
                Some(action @ ("watch"|"unwatch"))=>{
                    let enable = action=="watch";
                    let target = peers.iter().find(|peer| if enable {
                        matches!(peer.screen, RemoteScreen::Available{..})
                    } else {
                        peer.microphone == RemoteMic::Open && matches!(peer.screen, RemoteScreen::Watching{..})
                    }).expect("selectable screen");
                    assert!(call.send(VoiceCommand::Watch {peer:target.clone(),enable}));
                }
                Some(mode @ ("save"|"auto"))=>{
                    let target = peers.iter().find(|peer|matches!(peer.screen,RemoteScreen::Watching{audio:Some(_),..})).expect("screen with audio");
                    assert!(call.send(VoiceCommand::ScreenQuality{peer:target.clone(), save:mode=="save"}));
                }
                Some(action @ ("silent-screen"|"restore-screen"))=>{
                    let target=peers.iter().find(|peer|matches!(peer.screen,RemoteScreen::Watching{audio:Some(_),..})).expect("display audio");
                    assert!(call.send(VoiceCommand::ScreenVolume{peer:target.clone(),percent:if action=="silent-screen" {0} else {100}}));
                }
                Some(action @ ("quiet"|"restore"))=>{
                    let peer=peers.iter().find(|peer|peer.microphone==RemoteMic::Open).expect("open microphone");
                    assert!(call.send(VoiceCommand::Volume{peer:peer.clone(),level:if action=="quiet"{0.0}else{1.0}}));
                }
                Some("server")=>assert!(call.send(VoiceCommand::Server(true))),
                Some("peer-first")=>assert!(call.send(VoiceCommand::Server(false))),
                Some("deafen")=>assert!(call.send(VoiceCommand::Deafen(true))),
                Some("listen")=>assert!(call.send(VoiceCommand::Deafen(false))),
                Some("mute")=>assert!(call.send(VoiceCommand::Mute)),
                _=>break,
            },
            event=call.recv()=>{
                let event=event.expect("event");
                if let VoiceEvent::Roster(list) = event {
                    println!("Routing {:?}", call.routing().1);
                    for remote in &list {
                        println!("RemoteMic {:?}", remote.microphone);
                        if let RemoteScreen::Watching{stats:Some(sample),audio:Some(_),..}=&remote.screen {
                            println!("Display {} kbps {} decoded", sample.kbps, sample.decoded_frames);
                            if sample.fps>0 && sample.kbps>0 {
                                println!("Measured {}x{}",sample.width,sample.height);
                            }
                        }
                        println!("{}",match remote.screen {
                            RemoteScreen::None => "Screen absent",
                            RemoteScreen::Available{..} => "Screen available",
                            RemoteScreen::Watching{paused:true,..} => "Screen paused",
                            RemoteScreen::Watching{startup:FirstFrame::Refreshing{attempt:RefreshAttempt::First,..},..} => "Refreshing screen",
                            RemoteScreen::Watching{startup:FirstFrame::Refreshing{attempt:RefreshAttempt::Last,..},..} => "Retrying screen",
                            RemoteScreen::Watching{..} => "Watching screen",
                        });
                    }
                    peers = list;
                    continue;
                }
                if let VoiceEvent::Audio {peer, ..} = event {
                    assert!(peers.contains(&peer));
                    println!("Audio");
                    continue;
                }
                println!("{event:?}");
                if matches!(event, VoiceEvent::Ended(_)) {break;}
            }
        }
    }
}

// Verify that browser retirement persists through fresh native logins,
// then clear the private archive while the independent call keeps running.
async fn check_archive(config: PresenceConfig) {
    let GroupReply::Snapshot { groups } = group_command(config.clone(), GroupCommand::List)
        .await
        .unwrap()
    else {
        panic!("snapshot")
    };
    let dm = groups
        .iter()
        .find(|g| {
            g.direct.as_ref().is_some_and(|d| {
                d.state == clarity_protocol::DirectState::Archived && d.ended_at.is_some()
            })
        })
        .expect("archive");
    let [channel] = dm.channels.as_slice() else {
        panic!("one archive channel")
    };
    let GroupReply::Messages { messages, .. } = group_command(
        config.clone(),
        GroupCommand::History {
            group_id: dm.id.clone(),
            channel_id: channel.id.clone(),
            before: None,
        },
    )
    .await
    .unwrap() else {
        panic!("archive history")
    };
    assert!(
        matches!(messages.as_slice(),[first,last] if first.body.starts_with("Private browser note @") && last.body.starts_with("Private native reply @") && first.reactions.as_deref()==Some(&[]) && matches!(&last.reply,Some(clarity_protocol::ReplyPreview::Visible{excerpt,..}) if excerpt==first.body.trim()))
    );
    let result = group_command(config, GroupCommand::EraseArchive { id: dm.id.clone() })
        .await
        .unwrap();
    assert!(matches!(result,GroupReply::Snapshot{groups} if groups.iter().all(|g|g.id!=dm.id)));
}

async fn check_files(config: PresenceConfig, group: &str, channel: &str) {
    let client = clarity_client::presence::FileClient {
        config: config.clone(),
        primary: None,
        group_id: group.into(),
        channel_id: channel.into(),
    };
    let history = GroupCommand::History {
        group_id: group.into(),
        channel_id: channel.into(),
        before: None,
    };
    let GroupReply::Messages { messages, .. } = group_command(config, history).await.unwrap()
    else {
        panic!("history")
    };
    let message = messages.last().unwrap();
    let attachment = message.attachment.as_ref().expect("browser image");
    let image = client
        .fetch(&message.id, attachment, false, &|_| ())
        .await
        .unwrap();
    let thumbnail = client
        .fetch(&message.id, attachment, true, &|_| ())
        .await
        .unwrap();
    for (bytes, width) in [(image, 640u32), (thumbnail, 384u32)] {
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(bytes[16..20], width.to_be_bytes());
    }
    let nonce = uuid::Uuid::new_v4().to_string();
    for _ in 0..2 {
        client
            .upload(
                "native.txt",
                &vec![b'n'; 8193],
                FILE_CAPTION,
                &nonce,
                &|_| (),
            )
            .await
            .unwrap();
    }
}
