use ashpd::desktop::{
    ResponseError,
    file_chooser::{FileFilter, SelectedFiles},
};
use std::path::PathBuf;

pub(super) async fn pick(videos: bool) -> Result<Option<PathBuf>, ()> {
    let filter = match videos {
        true => FileFilter::new("Images, videos and text")
            .mimetype("video/mp4")
            .mimetype("video/x-m4v")
            .mimetype("video/quicktime")
            .mimetype("video/webm"),
        false => FileFilter::new("Images and text"),
    };
    let request = SelectedFiles::open_file()
        .title("Attach a file")
        .multiple(false)
        .filter(
            filter
                .mimetype("image/png")
                .mimetype("image/jpeg")
                .mimetype("text/plain"),
        )
        .send()
        .await
        .map_err(|_| ())?;
    selected_path(request.response())
}

fn selected_path(result: Result<SelectedFiles, ashpd::Error>) -> Result<Option<PathBuf>, ()> {
    let selection = match result {
        Ok(selection) => selection,
        // GTK can report Other when Escape dismisses the dialog. Neither
        // dismissal grants access. Transport failures still surface to chat.
        Err(ashpd::Error::Response(ResponseError::Cancelled | ResponseError::Other)) => {
            return Ok(None);
        }
        Err(_) => return Err(()),
    };
    let [uri] = selection.uris() else {
        return Err(());
    };
    url::Url::parse(uri.as_str())
        .map_err(|_| ())?
        .to_file_path()
        .map(Some)
}

#[test]
fn dismissals_are_silent_but_missing_or_malformed_replies_are_errors() {
    for response in [ResponseError::Cancelled, ResponseError::Other] {
        assert_eq!(
            selected_path(Err(ashpd::Error::Response(response))),
            Ok(None)
        );
    }
    assert_eq!(selected_path(Err(ashpd::Error::NoResponse)), Err(()));
    assert_eq!(selected_path(Ok(SelectedFiles::default())), Err(()));
}

#[cfg(test)]
#[tokio::test]
#[ignore = "requires scripts/test-linux-picker.sh and a private GTK portal"]
async fn linux_attachment_picker_selects_and_cancels() {
    use crate::downloads::{Export, save};
    use clarity_protocol::FileKind;

    let root = PathBuf::from(std::env::var_os("CLARITY_PICKER_ROOT").unwrap());
    let bytes = b"Clarity portal test";
    let saved = save(Export::Attachment(FileKind::Text), bytes).unwrap();
    assert_eq!(saved.parent(), Some(root.join("My Downloads").as_path()));
    let selected = pick(false).await.unwrap().expect("selection");
    assert_eq!(selected, saved);
    assert_eq!(std::fs::read(selected).unwrap(), bytes);
    assert_eq!(pick(false).await, Ok(None));
    assert_eq!(pick(false).await, Ok(None));
    std::fs::remove_file(saved).unwrap();
}
