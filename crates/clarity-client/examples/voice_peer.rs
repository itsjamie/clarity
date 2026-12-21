//! Disposable Chromium interoperability peer. Loopback, stdin invitation,
//! fresh in-memory identity, synthetic input and discarded output only.
use clarity_client::{
    presence::{PresenceConfig, group_command},
    voice::*,
};
use clarity_protocol::{ChannelKind, GroupCommand, GroupReply};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, BufReader};

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::DEBUG)
        .with_target(true)
        .with_env_filter("off,clarity_client::voice=debug")
        .with_writer(std::io::stderr)
        .init();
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
    let voice = group
        .channels
        .iter()
        .find(|c| c.kind == ChannelKind::Voice)
        .unwrap();
    let (call, mut events) = VoiceCall::start(
        &tokio::runtime::Handle::current(),
        config(),
        None,
        group.id.clone(),
        voice.id.clone(),
        VoiceOutput::Test {
            echo_cancel: VoiceProcessing::echo_supported(),
        },
        || {},
    );
    let mut peers: Vec<VoicePeer> = vec![];
    let processing = if VoiceProcessing::supported() {
        VoiceProcessing {
            noise_suppression: true,
            automatic_gain: true,
        }
    } else {
        VoiceProcessing::OFF
    };
    let mut held = None;
    loop {
        tokio::select! {
            line=lines.next_line()=>match line.unwrap().as_deref(){
                Some("tap")=>{
                    let (release, press) = voice_press();
                    drop(release);
                    assert!(call.send(VoiceCommand::Hold(VoiceInput::Test(processing),press)));
                }
                Some("hold")=>{
                    let (release,press)=voice_press();
                    held=Some(release);
                    assert!(call.send(VoiceCommand::Hold(VoiceInput::Test(processing),press)));
                }
                Some("release")=>drop(held.take().expect("active key")),
                Some("speak")=>assert!(call.send(VoiceCommand::Unmute(VoiceInput::Test(processing)))),
                Some("quiet")=>assert!(call.send(VoiceCommand::Volume{sid:peers[0].sid.clone(),level:0.0})),
                Some("restore")=>assert!(call.send(VoiceCommand::Volume{sid:peers[0].sid.clone(),level:1.0})),
                Some("deafen")=>assert!(call.send(VoiceCommand::Deafen(true))),
                Some("listen")=>assert!(call.send(VoiceCommand::Deafen(false))),
                Some("mute")=>assert!(call.send(VoiceCommand::Mute)),
                _=>break,
            },
            event=events.recv()=>{
                let event=event.expect("event");
                if let VoiceEvent::Roster(list)=event {peers=list;continue;}
                if let VoiceEvent::Audio {peer, ..} = event {
                    assert!(peers.contains(&peer));
                    println!("Audio");
                    continue;
                }
                println!("{event:?}");
                if event==VoiceEvent::Ended {break;}
            }
        }
    }
}
