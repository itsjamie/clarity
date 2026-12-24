//! Each open chat has an independent attachment operation. No progress,
//! auth credentials or file contents are persisted in application settings.
use super::{Access, Page, State as ChatState};
use clarity_client::presence::FileClient;
use clarity_protocol::{Attachment, ChannelMessage, FileKind, GroupError};
use tokio::{runtime::Handle, sync::oneshot};

#[path = "channel_file_io.rs"]
mod io;
use io::Draft;

#[derive(Clone)]
pub(super) enum Job {
    Pick,
    Upload(Draft),
    Read {
        id: String,
        file: Attachment,
        preview: bool,
    },
}

enum Done {
    Cancelled,
    Chosen(Draft),
    Stored,
    Saved(std::path::PathBuf),
    Image(egui::TextureHandle),
}
type Outcome = Result<Done, &'static str>;

/// Idle accepts pick or read. A unique receiver binds Running to one job.
/// Picking produces a local Chosen draft. Only an explicit Send starts
/// Upload. Failed uploads enter Retry with identical bytes and nonce.
/// Other failures, stored and saved enter Notice. Preview is pinned to a
/// visible attachment. Removal or expiry retires reads and textures.
/// Dismissal returns to Idle. While history waits for a retry, reads and
/// previews retire but a picker, selection or upload carries on. Denial
/// retires all state and drops the receiver. No terminal state and no
/// automatic retries. Only the system dialog can cancel a pick.
#[derive(Default)]
enum State {
    #[default]
    Idle,
    Running(Job, oneshot::Receiver<Outcome>),
    Chosen(Draft),
    Retry(Draft, &'static str),
    Preview(String, Attachment, egui::TextureHandle),
    Notice(String),
}

impl State {
    fn dismiss(&mut self) {
        *self = Self::Idle;
    }

    fn begin(&mut self, job: Job, access: Access, rx: oneshot::Receiver<Outcome>) -> bool {
        match (&*self, &job) {
            (Self::Idle | Self::Notice(_), Job::Pick) if access == Access::Writable => {}
            (
                Self::Idle | Self::Notice(_) | Self::Preview(..),
                Job::Read {
                    file: Attachment::Available { .. },
                    ..
                },
            ) => {}
            (Self::Chosen(d) | Self::Retry(d, _), Job::Upload(upload))
                if access == Access::Writable
                    && d.nonce == upload.nonce
                    && d.name == upload.name
                    && std::sync::Arc::ptr_eq(&d.bytes, &upload.bytes) => {}
            _ => return false,
        }
        *self = Self::Running(job, rx);
        true
    }

    /// Nothing on screen vouches for a message while history is missing.
    fn suspend(&mut self) {
        if matches!(self, Self::Running(Job::Read { .. }, _) | Self::Preview(..)) {
            *self = Self::Idle;
        }
    }

    fn reconcile(&mut self, page: &Page) {
        match self {
            Self::Running(Job::Read { id, file, .. }, _) | Self::Preview(id, file, _)
                if !page
                    .messages
                    .iter()
                    .any(|m| m.id == *id && m.attachment.as_ref() == Some(file)) =>
            {
                *self = Self::Idle
            }
            _ => {}
        }
    }

    fn finish(&mut self, result: Outcome) {
        let Self::Running(job, _) = self else { return };
        *self = match (job, result) {
            (Job::Pick, Ok(Done::Chosen(d))) => Self::Chosen(d),
            (Job::Upload(d), Err(error)) => Self::Retry(d.clone(), error),
            (Job::Upload(_), Ok(Done::Stored)) => {
                Self::Notice("File shared. See latest messages.".into())
            }
            (
                Job::Read {
                    id,
                    file,
                    preview: true,
                },
                Ok(Done::Image(texture)),
            ) => Self::Preview(id.clone(), file.clone(), texture),
            (Job::Read { preview: false, .. }, Ok(Done::Saved(path))) => {
                Self::Notice(format!("Saved to {}", path.display()))
            }
            (_, Err(error)) => Self::Notice(error.into()),
            _ => Self::Idle,
        }
    }
}

#[derive(Default)]
pub(super) struct Files(State);

impl Files {
    #[cfg(test)]
    pub(super) fn with_preview(message: &ChannelMessage, texture: egui::TextureHandle) -> Self {
        Self(State::Preview(
            message.id.clone(),
            message.attachment.clone().unwrap(),
            texture,
        ))
    }

    pub(super) fn poll(&mut self, chat: &ChatState) {
        match chat {
            ChatState::Ready { page, .. }
            | ChatState::Pending {
                previous: Some(page),
                ..
            } => self.0.reconcile(page),
            ChatState::Initial | ChatState::Pending { .. } | ChatState::Retry { .. } => {
                self.0.suspend()
            }
            ChatState::Denied(_) => self.0.dismiss(),
        }
        if let State::Running(_, rx) = &mut self.0 {
            match rx.try_recv() {
                Ok(outcome) => self.0.finish(outcome),
                Err(oneshot::error::TryRecvError::Closed) => {
                    self.0.finish(Err("File operation interrupted."))
                }
                Err(oneshot::error::TryRecvError::Empty) => {}
            }
        }
    }

    pub(super) fn launch(
        &mut self,
        job: Job,
        access: Access,
        ctx: egui::Context,
        runtime: Option<&Handle>,
        client: Option<FileClient>,
    ) {
        let (mut tx, rx) = oneshot::channel();
        if !self.0.begin(job.clone(), access, rx) {
            return;
        }
        let (Some(rt), Some(client)) = (runtime, client) else {
            self.0.finish(Err("File service unavailable."));
            return;
        };
        rt.spawn(async move {
            tokio::select! {
                biased;
                _=tx.closed()=>{},
                result=perform(job,client,&ctx)=>{
                    let _=tx.send(result);
                    ctx.request_repaint();
                }
            }
        });
    }

    pub(super) fn row(&self, ui: &mut egui::Ui, message: &ChannelMessage) -> Option<Job> {
        let file = message.attachment.as_ref()?;
        let Attachment::Available {
            kind,
            name,
            size,
            expires_at,
        } = file
        else {
            ui.small("Attachment expired");
            return None;
        };
        let mut action = None;
        let enabled = matches!(self.0, State::Idle | State::Notice(_) | State::Preview(..));
        ui.horizontal_wrapped(|ui| {
            ui.label(name);
            ui.small(format!("{} KiB", size.div_ceil(1024)));
            if let Ok(stamp) = time::OffsetDateTime::from_unix_timestamp(*expires_at as i64) {
                ui.small(format!(
                    "Expires {} {:02}:{:02} UTC",
                    stamp.date(),
                    stamp.hour(),
                    stamp.minute()
                ));
            }
            for (label, preview) in [("Preview image", true), ("Download", false)] {
                if preview && *kind == FileKind::Text {
                    continue;
                }
                if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                    action = Some(Job::Read {
                        id: message.id.clone(),
                        file: file.clone(),
                        preview,
                    });
                }
            }
        });
        if let State::Preview(id, _, texture) = &self.0
            && *id == message.id
        {
            ui.add(
                egui::Image::new(texture)
                    .max_width(ui.available_width())
                    .maintain_aspect_ratio(true),
            );
        }
        action
    }

    pub(super) fn attach(&self, ui: &mut egui::Ui) -> Option<Job> {
        let mut job = None;
        ui.add_enabled_ui(matches!(self.0, State::Idle | State::Notice(_)), |ui| {
            ui.menu_button(egui::RichText::new("+").size(24.), |ui| {
                if ui.button("Attach image or text file").clicked() {
                    job = Some(Job::Pick);
                    ui.close();
                }
                ui.small("PNG, JPEG or TXT up to 4 MiB. Shared separately for 7 days.");
            })
            .response
            .on_hover_text("Add attachment");
        });
        job
    }

    pub(super) fn controls(&mut self, ui: &mut egui::Ui) -> Option<Job> {
        if matches!(self.0, State::Idle) {
            return None;
        }
        let mut action = None;
        ui.horizontal_wrapped(|ui| {
            let dismiss = match &self.0 {
                State::Idle => return,
                State::Running(job, _) => {
                    ui.spinner();
                    ui.label(match job {
                        // Cancelling here would leave the system dialog open
                        // with nothing to receive its file.
                        Job::Pick => {
                            ui.label("Choose a file in the open window, or cancel there");
                            return;
                        }
                        Job::Upload(_) => "Uploading",
                        Job::Read { .. } => "Fetching file",
                    });
                    "Cancel transfer"
                }
                State::Chosen(d) | State::Retry(d, _) => {
                    ui.label(format!("{} ({} KiB)", d.name, d.bytes.len().div_ceil(1024)));
                    let label = if let State::Retry(_, reason) = &self.0 {
                        ui.label(*reason);
                        "Retry upload"
                    } else {
                        "Send file"
                    };
                    if ui.button(label).clicked() {
                        action = Some(Job::Upload(d.clone()));
                    }
                    "Cancel upload"
                }
                State::Notice(text) => {
                    ui.label(text);
                    "Dismiss"
                }
                State::Preview(..) => "Hide preview",
            };
            if ui.button(dismiss).clicked() {
                self.0.dismiss();
            }
        });
        action
    }
}

fn error(reason: GroupError) -> &'static str {
    match reason {
        GroupError::Invalid => "Check the file type and name. Use a short name with one extension.",
        GroupError::Forbidden | GroupError::NotFound => "Access changed or file unavailable.",
        GroupError::LimitReached => "Storage or transfer limit reached.",
        GroupError::RateLimited => "Too many transfers. Try again in a minute.",
        _ => "Transfer interrupted. Check history before retrying.",
    }
}

async fn perform(job: Job, client: FileClient, ctx: &egui::Context) -> Outcome {
    match job {
        Job::Pick => {
            let Some(path) = io::pick()
                .await
                .map_err(|_| "Cannot open the file chooser.")?
            else {
                return Ok(Done::Cancelled);
            };
            tokio::task::spawn_blocking(move || io::read(&path))
                .await
                .ok()
                .and_then(Result::ok)
                .map(Done::Chosen)
                .ok_or("Choose a readable PNG, JPEG or TXT file up to 4 MiB.")
        }
        Job::Upload(d) => {
            client
                .upload(&d.name, &d.bytes, &d.nonce)
                .await
                .map_err(error)?;
            Ok(Done::Stored)
        }
        Job::Read { id, file, preview } => {
            let Attachment::Available { kind, .. } = file else {
                return Err("Attachment expired.");
            };
            let bytes = client.fetch(&id, &file, preview).await.map_err(error)?;
            if preview {
                let image = tokio::task::spawn_blocking(move || io::thumbnail(&bytes))
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .ok_or("Invalid preview.")?;
                Ok(Done::Image(ctx.load_texture(
                    "attachment",
                    image,
                    egui::TextureOptions::LINEAR,
                )))
            } else {
                tokio::task::spawn_blocking(move || {
                    crate::downloads::save(crate::downloads::Export::Attachment(kind), &bytes)
                })
                .await
                .ok()
                .and_then(Result::ok)
                .map(Done::Saved)
                .ok_or("Could not save the file. Check your Downloads folder.")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft() -> Draft {
        Draft {
            name: "notes.txt".into(),
            bytes: std::sync::Arc::from(&b"abc"[..]),
            nonce: "test".into(),
        }
    }

    #[test]
    fn only_explicit_send_and_retry_can_upload_the_exact_selection() {
        let mut state = State::Idle;
        let d = draft();
        let begin = |s: &mut State, job, access| s.begin(job, access, oneshot::channel().1);
        assert!(!begin(&mut state, Job::Pick, Access::Archive));
        assert!(!begin(&mut state, Job::Upload(d.clone()), Access::Writable));
        assert!(begin(&mut state, Job::Pick, Access::Writable));
        assert!(!begin(&mut state, Job::Pick, Access::Writable));
        state.finish(Ok(Done::Cancelled));
        assert!(matches!(state, State::Idle));
        assert!(begin(&mut state, Job::Pick, Access::Writable));
        state.finish(Ok(Done::Chosen(d.clone())));
        assert!(matches!(state, State::Chosen(_)));
        for _ in 0..2 {
            assert!(!begin(&mut state, Job::Upload(draft()), Access::Writable));
            assert!(!begin(&mut state, Job::Upload(d.clone()), Access::Archive));
            assert!(begin(&mut state, Job::Upload(d.clone()), Access::Writable));
            state.finish(Err("offline"));
            assert!(matches!(state, State::Retry(_, "offline")));
        }
        assert!(begin(&mut state, Job::Upload(d), Access::Writable));
        state.finish(Ok(Done::Stored));
        assert!(matches!(state, State::Notice(_)));
        assert!(begin(&mut state, Job::Pick, Access::Writable));
        state.finish(Err("cancelled"));
        assert!(matches!(state, State::Notice(_)));
        state.dismiss();
        state.finish(Ok(Done::Chosen(draft())));
        assert!(matches!(state, State::Idle));
    }

    #[test]
    fn closing_and_reopening_a_picker_retires_the_old_receiver() {
        let mut files = Files::default();
        let chat = super::super::tests::open();
        let (old, rx) = oneshot::channel();
        assert!(files.0.begin(Job::Pick, Access::Writable, rx));
        files.0.dismiss();
        let (new, rx) = oneshot::channel();
        assert!(files.0.begin(Job::Pick, Access::Writable, rx));
        assert!(old.send(Ok(Done::Chosen(draft()))).is_err());
        files.poll(&chat.state);
        assert!(matches!(files.0, State::Running(..)));
        drop(new);
        files.poll(&chat.state);
        assert!(matches!(files.0, State::Notice(_)));
    }

    #[test]
    fn a_failed_history_read_keeps_uploads_but_denial_retires_them() {
        let retry = ChatState::Retry {
            request: super::super::Request::Read(None),
            error: GroupError::RateLimited,
        };
        let d = draft();
        let upload = Job::Upload(d.clone());
        let mut files = Files(State::Chosen(d.clone()));
        let (tx, rx) = oneshot::channel();
        files.poll(&retry);
        assert!(files.0.begin(upload.clone(), Access::Writable, rx));
        files.poll(&retry);
        assert!(!tx.is_closed());
        assert!(tx.send(Err("offline")).is_ok());
        files.poll(&retry);
        assert!(matches!(&files.0, State::Retry(kept, _) if kept.nonce == d.nonce));
        let (tx, rx) = oneshot::channel();
        assert!(files.0.begin(upload, Access::Writable, rx));
        files.poll(&ChatState::Denied(GroupError::Forbidden));
        assert!(tx.is_closed());
        assert!(matches!(files.0, State::Idle));
        let (tx, rx) = oneshot::channel();
        let read = Job::Read {
            id: "old".into(),
            file: Attachment::Available {
                kind: FileKind::Png,
                name: "a.png".into(),
                size: 128,
                expires_at: 123,
            },
            preview: true,
        };
        assert!(files.0.begin(read, Access::Writable, rx));
        files.poll(&retry);
        assert!(tx.is_closed());
    }

    #[test]
    fn archives_allow_downloads_but_expiry_retires_previews_and_reads() {
        let mut chat = super::super::tests::open();
        let ChatState::Ready { page, .. } = &mut chat.state else {
            panic!()
        };
        let file = Attachment::Available {
            kind: FileKind::Png,
            name: "a.png".into(),
            size: 128,
            expires_at: 123,
        };
        page.messages[0].attachment = Some(file.clone());
        let read = |preview| Job::Read {
            id: "old".into(),
            file: file.clone(),
            preview,
        };
        let mut state = State::Idle;
        assert!(state.begin(read(false), Access::Archive, oneshot::channel().1));
        state.finish(Ok(Done::Saved("saved.png".into())));
        assert!(matches!(state,State::Notice(ref path) if path.contains("saved.png")));
        for _ in 0..2 {
            assert!(state.begin(read(true), Access::Archive, oneshot::channel().1));
            let image = egui::ColorImage::from_rgba_unmultiplied([1, 1], &[0; 4]);
            state.finish(Ok(Done::Image(egui::Context::default().load_texture(
                "test",
                image,
                egui::TextureOptions::LINEAR,
            ))));
            state.reconcile(page);
            assert!(matches!(state, State::Preview(..)));
        }
        page.messages[0].attachment = Some(Attachment::Expired);
        state.reconcile(page);
        assert!(matches!(state, State::Idle));
        let (tx, rx) = oneshot::channel();
        assert!(state.begin(read(false), Access::Archive, rx));
        state.reconcile(page);
        assert!(tx.is_closed());
        assert!(matches!(state, State::Idle));
        assert!(!state.begin(
            Job::Read {
                id: "old".into(),
                file: Attachment::Expired,
                preview: false
            },
            Access::Archive,
            oneshot::channel().1
        ));
    }
}
