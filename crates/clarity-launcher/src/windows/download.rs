//! Downloads the official installer and proves it is the expected file.

use super::setup::{Event, Problem, Step};
use reqwest::{Client, Response, StatusCode, header, redirect::Policy};
use sha2::{Digest, Sha256};
use std::{fs, io::Write, os::windows::fs::OpenOptionsExt, path::Path, time::Duration};
use tokio::{sync::mpsc::UnboundedSender, time::sleep};

pub struct Package {
    pub url: String,
    pub size: u64,
    pub sha256: &'static str,
}

/// How long to wait after so many failures in a row, or `None` to give up.
///
/// While nothing has arrived, the address or the connection is wrong, and the person
/// should know soon. After that the connection usually comes back, and what is here
/// is worth waiting for: about half an hour, unless the person stops it.
fn pause(failures: u32, started: bool) -> Option<Duration> {
    let tries = if started { 60 } else { 1 };
    (failures <= tries).then(|| Duration::from_secs((1 << failures.min(5)).min(30)))
}

enum Stop {
    /// The connection failed. What arrived so far is still good.
    Lost(Problem),
    Final(Problem),
}

fn lost(error: reqwest::Error) -> Stop {
    // The URL is a constant; the cause is the useful part.
    let cause = format!("{:#}", anyhow::Error::from(error.without_url()));
    Stop::Lost(Problem::Offline(cause))
}

struct Partial {
    file: fs::File,
    bytes: u64,
}

impl Partial {
    async fn fetch(
        &mut self,
        client: &Client,
        package: &Package,
        tx: &UnboundedSender<Event>,
    ) -> Result<(), Stop> {
        let mut request = client.get(&package.url);
        if self.bytes > 0 {
            request = request.header(header::RANGE, format!("bytes={}-", self.bytes));
        }
        let mut response = request.send().await.map_err(lost)?;
        match response.status() {
            StatusCode::PARTIAL_CONTENT if continues_at(&response, self.bytes) => {}
            // The server sent the whole file again.
            StatusCode::OK => self.restart().map_err(Stop::Final)?,
            status
                if status.is_server_error()
                    || status == StatusCode::TOO_MANY_REQUESTS
                    || status == StatusCode::REQUEST_TIMEOUT =>
            {
                return Err(Stop::Lost(unavailable(status)));
            }
            status => return Err(Stop::Final(unavailable(status))),
        }
        while let Some(chunk) = response.chunk().await.map_err(lost)? {
            let before = self.bytes / 1_000_000;
            self.bytes += chunk.len() as u64;
            if self.bytes > package.size {
                return Err(Stop::Final(Problem::Damaged));
            }
            self.file
                .write_all(&chunk)
                .map_err(|e| Stop::Final(disk(&e)))?;
            if self.bytes / 1_000_000 != before {
                let _ = tx.send(Event::Step(Step::Downloading(self.bytes)));
            }
        }
        if self.bytes < package.size {
            return Err(Stop::Lost(Problem::Offline(
                "The connection closed early".into(),
            )));
        }
        Ok(())
    }

    fn restart(&mut self) -> Result<(), Problem> {
        if self.bytes > 0 {
            use std::io::Seek;
            self.file
                .set_len(0)
                .and_then(|()| self.file.rewind())
                .map_err(|e| disk(&e))?;
            self.bytes = 0;
        }
        Ok(())
    }
}

fn unavailable(status: StatusCode) -> Problem {
    Problem::Unavailable(format!("The server answered {status}"))
}

fn continues_at(response: &Response, bytes: u64) -> bool {
    bytes > 0
        && response
            .headers()
            .get(header::CONTENT_RANGE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.starts_with(&format!("bytes {bytes}-")))
}

pub fn disk(error: &std::io::Error) -> Problem {
    Problem::Installer(format!("Could not write the file: {error}"))
}

/// Fetches the package to a new file. A dropped connection continues where it
/// stopped. Returns early when the attempt's channel closes. The file is not to be
/// trusted before it is `verified`.
pub async fn download(
    package: &Package,
    path: &Path,
    tx: &UnboundedSender<Event>,
) -> Result<(), Problem> {
    // Tests do not wait.
    let second = if cfg!(test) { 0.002 } else { 1. };
    let client = Client::builder()
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| Problem::Offline(e.to_string()))?;
    let mut partial = Partial {
        file: fs::File::create_new(path).map_err(|e| disk(&e))?,
        bytes: 0,
    };
    let stopped = || Problem::Offline("Setup was stopped".into());
    let mut failures = 0;
    loop {
        let before = partial.bytes;
        let end = tokio::select! {
            end = partial.fetch(&client, package, tx) => end,
            () = tx.closed() => return Err(stopped()),
        };
        match end {
            Ok(()) => break,
            Err(Stop::Final(problem)) => return Err(problem),
            Err(Stop::Lost(problem)) => {
                failures = if partial.bytes > before {
                    1
                } else {
                    failures + 1
                };
                let Some(pause) = pause(failures, partial.bytes > 0) else {
                    return Err(problem);
                };
                if partial.bytes > 0 {
                    let _ = tx.send(Event::Step(Step::Reconnecting(partial.bytes)));
                }
                tokio::select! {
                    () = sleep(pause.mul_f64(second)) => {}
                    () = tx.closed() => return Err(stopped()),
                }
            }
        }
    }
    partial.file.sync_all().map_err(|e| disk(&e))
}

/// Checks the file on disk and keeps it open without write or delete sharing, so
/// the bytes that were checked are the bytes that run.
pub fn verified(package: &Package, path: &Path) -> Result<fs::File, Problem> {
    const FILE_SHARE_READ: u32 = 1;
    let mut file = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
        .map_err(|e| disk(&e))?;
    let mut digest = Sha256::new();
    let bytes = std::io::copy(&mut file, &mut digest).map_err(|e| disk(&e))?;
    if bytes == package.size && format!("{:x}", digest.finalize()) == package.sha256 {
        Ok(file)
    } else {
        Err(Problem::Damaged)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
        thread,
    };
    use tokio::sync::mpsc::unbounded_channel;

    const BODY: &[u8] = b"official installer bytes";

    fn package(url: String, body: &[u8]) -> Package {
        Package {
            url,
            size: body.len() as u64,
            sha256: Box::leak(format!("{:x}", Sha256::digest(body)).into_boxed_str()),
        }
    }

    /// Answers one connection per reply. Returns the Range header of each request.
    fn serve(replies: Vec<Vec<u8>>) -> (String, thread::JoinHandle<Vec<Option<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/installer.exe", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            replies
                .into_iter()
                .map(|reply| {
                    let (mut stream, _) = listener.accept().unwrap();
                    let range = BufReader::new(stream.try_clone().unwrap())
                        .lines()
                        .map_while(Result::ok)
                        .take_while(|line| !line.is_empty())
                        .filter_map(|line| {
                            line.to_ascii_lowercase()
                                .strip_prefix("range: ")
                                .map(str::to_owned)
                        })
                        .last();
                    stream.write_all(&reply).unwrap();
                    range
                })
                .collect()
        });
        (url, server)
    }

    fn reply(status: &str, headers: &str, length: usize, body: &[u8]) -> Vec<u8> {
        let mut out = format!(
            "HTTP/1.1 {status}\r\ncontent-length: {length}\r\nconnection: close\r\n{headers}\r\n"
        )
        .into_bytes();
        out.extend_from_slice(body);
        out
    }

    /// What setup does: download, then verify. Also returns the reported steps.
    fn run(package: &Package) -> (Result<(), Problem>, Vec<u8>, Vec<Step>) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("installer.exe");
        let (tx, mut rx) = unbounded_channel();
        let result = tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(download(package, &path, &tx))
            .and_then(|()| verified(package, &path).map(drop));
        let steps = std::iter::from_fn(|| rx.try_recv().ok())
            .map(|event| match event {
                Event::Step(step) => step,
                _ => panic!("only steps are reported here"),
            })
            .collect();
        (result, fs::read(path).unwrap(), steps)
    }

    #[test]
    fn a_dropped_download_continues_where_it_stopped() {
        let (url, server) = serve(vec![
            reply("200 OK", "", BODY.len(), &BODY[..10]),
            reply(
                "206 Partial Content",
                "content-range: bytes 10-23/24\r\n",
                BODY.len() - 10,
                &BODY[10..],
            ),
        ]);
        let (result, file, steps) = run(&package(url, BODY));
        result.unwrap();
        assert_eq!(file, BODY);
        assert_eq!(server.join().unwrap(), [None, Some("bytes=10-".into())]);
        assert_eq!(steps, [Step::Reconnecting(10)]);
    }

    #[test]
    fn a_long_outage_keeps_what_arrived() {
        let mut replies = vec![reply("200 OK", "", BODY.len(), &BODY[..10])];
        replies.extend((0..20).map(|_| reply("503 Service Unavailable", "", 0, b"")));
        replies.push(reply(
            "206 Partial Content",
            "content-range: bytes 10-23/24\r\n",
            BODY.len() - 10,
            &BODY[10..],
        ));
        let (url, server) = serve(replies);
        let (result, file, _) = run(&package(url, BODY));
        result.unwrap();
        assert_eq!(file, BODY);
        server.join().unwrap();
    }

    #[test]
    fn waiting_depends_on_what_is_already_here() {
        assert_eq!(pause(1, false), Some(Duration::from_secs(2)));
        assert_eq!(pause(2, false), None);
        let total: Duration = (1..).map_while(|failures| pause(failures, true)).sum();
        assert!((25 * 60..35 * 60).contains(&total.as_secs()), "{total:?}");
    }

    #[test]
    fn a_server_that_cannot_resume_starts_the_file_again() {
        let (url, server) = serve(vec![
            reply("200 OK", "", BODY.len(), &BODY[..10]),
            reply("200 OK", "", BODY.len(), BODY),
        ]);
        let (result, file, _) = run(&package(url, BODY));
        result.unwrap();
        assert_eq!(file, BODY);
        server.join().unwrap();
    }

    #[test]
    fn a_busy_server_is_tried_again_and_a_missing_file_is_not() {
        let (url, server) = serve(vec![
            reply("503 Service Unavailable", "", 0, b""),
            reply("200 OK", "", BODY.len(), BODY),
        ]);
        run(&package(url, BODY)).0.unwrap();
        server.join().unwrap();
        for replies in [
            vec![reply("404 Not Found", "", 0, b"")],
            vec![reply("503 Service Unavailable", "", 0, b""); 2],
        ] {
            let (url, server) = serve(replies);
            assert!(matches!(
                run(&package(url, BODY)).0,
                Err(Problem::Unavailable(_))
            ));
            server.join().unwrap();
        }
    }

    #[test]
    fn a_different_or_larger_file_is_refused() {
        let mut other = BODY.to_vec();
        other[0] ^= 1;
        let (url, server) = serve(vec![reply("200 OK", "", other.len(), &other)]);
        assert!(matches!(run(&package(url, BODY)).0, Err(Problem::Damaged)));
        server.join().unwrap();
        let (url, server) = serve(vec![reply("200 OK", "", BODY.len(), BODY)]);
        assert!(matches!(
            run(&package(url, &BODY[..5])).0,
            Err(Problem::Damaged)
        ));
        server.join().unwrap();
    }

    #[test]
    fn a_server_that_cannot_be_reached_is_reported_soon() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        drop(listener);
        let (result, _, steps) = run(&package(url, BODY));
        assert!(matches!(result, Err(Problem::Offline(_))));
        assert!(steps.is_empty(), "nothing to reconnect to: {steps:?}");
    }

    #[test]
    fn closing_setup_stops_a_stalled_download() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("installer.exe");
        let (tx, rx) = unbounded_channel();
        let worker = thread::spawn(move || {
            tokio::runtime::Runtime::new().unwrap().block_on(download(
                &package(url, BODY),
                &path,
                &tx,
            ))
        });
        // The server accepts and never answers.
        let _open = listener.accept().unwrap();
        drop(rx);
        assert!(worker.join().unwrap().is_err());
    }

    #[test]
    fn only_the_expected_file_may_run() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("installer.exe");
        fs::write(&path, BODY).unwrap();
        let expected = package(String::new(), BODY);
        let held = verified(&expected, &path).unwrap();
        // Nobody can swap the file while it is held.
        assert!(fs::write(&path, b"other").is_err());
        assert!(fs::remove_file(&path).is_err());
        drop(held);
        fs::write(&path, b"partial").unwrap();
        assert!(matches!(verified(&expected, &path), Err(Problem::Damaged)));
    }
}
