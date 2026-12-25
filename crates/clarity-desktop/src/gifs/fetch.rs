//! What the group's own server has to say about GIFs. The app asks nobody else, and neither the
//! words of a search nor an address ever goes into an error or a log.

use std::{sync::OnceLock, time::Duration};

use clarity_protocol::{ApiError, ErrorCode, GifPage, GifSearch};
use reqwest::{Client, RequestBuilder, StatusCode, redirect::Policy};

/// The server lets nothing larger through.
const LARGEST_FILE: usize = 8 * 1024 * 1024;
const LARGEST_STILL: usize = 128 * 1024;
const LARGEST_PAGE: usize = 256 * 1024;

/// What to load of a GIF.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Of {
    File,
    /// The small picture that the server may have of it. It does not move.
    Still,
}

/// Where GIFs come from. The pass changes when the server starts again.
// Without Debug, so the pass stays out of diagnostic output.
#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct Way {
    /// The address of the server, without a slash at its end.
    pub server: String,
    /// From GroupSnapshot.gifs.
    pub pass: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Failure {
    /// There is no such GIF, or nobody can show it.
    Gone,
    /// The pass is from before the server started again.
    Refused,
    /// Too many for now.
    Busy,
    Unavailable,
}

impl Failure {
    fn of(status: StatusCode, code: Option<ErrorCode>) -> Self {
        match (status, code) {
            (StatusCode::NOT_FOUND, _) => Self::Gone,
            (StatusCode::FORBIDDEN, _) => Self::Refused,
            (StatusCode::TOO_MANY_REQUESTS, _) | (_, Some(ErrorCode::RateLimited)) => Self::Busy,
            _ => Self::Unavailable,
        }
    }
}

impl Way {
    /// The bytes of a GIF.
    pub async fn picture(self, name: String, of: Of) -> Result<Vec<u8>, Failure> {
        let (kind, most) = match of {
            Of::File => ("file", LARGEST_FILE),
            Of::Still => ("still", LARGEST_STILL),
        };
        let address = format!("{}/api/v1/gifs/{kind}/{name}", self.server);
        let request = client()?.get(address).query(&[("pass", &self.pass)]);
        answer(request, most).await
    }

    /// One page of what is there for some words, or of what is popular without any. The words go
    /// into the body, because an address ends up in logs.
    pub async fn search(self, query: String, page: u32) -> Result<GifPage, Failure> {
        let address = format!("{}/api/v1/gifs/search", self.server);
        let request = client()?.post(address).header("Origin", &self.server);
        let pass = self.pass;
        let request = request.json(&GifSearch { pass, query, page });
        let page = answer(request, LARGEST_PAGE).await?;
        serde_json::from_slice(&page).map_err(|_| Failure::Unavailable)
    }
}

fn client() -> Result<&'static Client, Failure> {
    static CLIENT: OnceLock<Option<Client>> = OnceLock::new();
    let build = || {
        let client = Client::builder()
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(10))
            // The server gives up on the service after thirty seconds.
            .timeout(Duration::from_secs(45));
        client.build().ok()
    };
    CLIENT
        .get_or_init(build)
        .as_ref()
        .ok_or(Failure::Unavailable)
}

async fn answer(request: RequestBuilder, most: usize) -> Result<Vec<u8>, Failure> {
    let lost = |_| Failure::Unavailable;
    let mut answer = request.send().await.map_err(lost)?;
    let status = answer.status();
    // An error is shorter than anything else.
    let mut bytes = vec![];
    while let Some(chunk) = answer.chunk().await.map_err(lost)? {
        if bytes.len() + chunk.len() > most {
            return Err(Failure::Unavailable);
        }
        bytes.extend_from_slice(&chunk);
    }
    if status == StatusCode::OK {
        return Ok(bytes);
    }
    let code = serde_json::from_slice::<ApiError>(&bytes).map(|error| error.code);
    Err(Failure::of(status, code.ok()))
}
