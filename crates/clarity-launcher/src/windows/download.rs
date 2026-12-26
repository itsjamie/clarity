//! Downloads the official installer and proves it is the expected file.

use super::setup::{Event, Problem, Step};
use futures_util::{TryStreamExt, stream};
use reqwest::{Client, Response, StatusCode, header, redirect::Policy};
use sha2::{Digest, Sha256};
use std::{
    cell::RefCell,
    fs,
    io::{Seek, SeekFrom, Write},
    ops::Range,
    os::windows::fs::OpenOptionsExt,
    path::Path,
    time::Duration,
};
use tokio::{sync::mpsc::UnboundedSender, time::sleep};

pub struct Package {
    pub url: String,
    pub size: u64,
    pub sha256: &'static str,
}

// A fast connection can take another part while a slow one is still busy.
const MAX_REQUESTS: usize = 4;
const PART_BYTES: u64 = 8 * 1024 * 1024;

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
    /// The server ignored Range. Use this response without another request.
    Whole(Response),
    /// The server rejected Range. Try an ordinary GET.
    RefusedRange,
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
    /// Only this synchronous write borrows the output. Each request advances its
    /// own offset, while progress counts bytes written across all the requests.
    fn write(
        &mut self,
        part: &mut Range<u64>,
        chunk: &[u8],
        tx: &UnboundedSender<Event>,
    ) -> Result<(), Stop> {
        let len = chunk.len() as u64;
        if len > part.end - part.start {
            return Err(Stop::Final(Problem::Damaged));
        }
        self.file
            .seek(SeekFrom::Start(part.start))
            .and_then(|_| self.file.write_all(chunk))
            .map_err(|e| Stop::Final(disk(&e)))?;
        part.start += len;
        let before = self.bytes / 1_000_000;
        self.bytes += len;
        if self.bytes / 1_000_000 != before {
            let _ = tx.send(Event::Step(Step::Downloading(self.bytes)));
        }
        Ok(())
    }

    fn restart(&mut self, tx: &UnboundedSender<Event>) -> Result<(), Problem> {
        if self.bytes > 0 {
            self.file.set_len(0).map_err(|e| disk(&e))?;
            self.bytes = 0;
            let _ = tx.send(Event::Step(Step::Downloading(0)));
        }
        Ok(())
    }
}

struct Download<'a> {
    client: Client,
    package: &'a Package,
    tx: &'a UnboundedSender<Event>,
    output: RefCell<Partial>,
}

impl Download<'_> {
    async fn read(&self, mut response: Response, part: &mut Range<u64>) -> Result<(), Stop> {
        if response
            .content_length()
            .is_some_and(|len| len > part.end - part.start)
        {
            return Err(Stop::Final(Problem::Damaged));
        }
        while let Some(chunk) = response.chunk().await.map_err(lost)? {
            self.output.borrow_mut().write(part, &chunk, self.tx)?;
        }
        if !part.is_empty() {
            return Err(Stop::Lost(Problem::Offline(
                "The connection closed early".into(),
            )));
        }
        Ok(())
    }

    async fn request(&self, part: &Range<u64>) -> Result<Response, Stop> {
        let mut request = self
            .client
            .get(&self.package.url)
            .header(header::ACCEPT_ENCODING, "identity");
        let size = self.package.size;
        let ranged = part.start > 0 || part.end < size;
        if part.end < size {
            request = request.header(
                header::RANGE,
                format!("bytes={}-{}", part.start, part.end - 1),
            );
        } else if part.start > 0 {
            request = request.header(header::RANGE, format!("bytes={}-", part.start));
        }
        let response = request.send().await.map_err(lost)?;
        match response.status() {
            StatusCode::PARTIAL_CONTENT if ranged => {
                let expected = format!("bytes {}-{}/{size}", part.start, part.end - 1);
                if response
                    .headers()
                    .get(header::CONTENT_RANGE)
                    .is_none_or(|value| value != &expected)
                {
                    return Err(Stop::Final(Problem::Damaged));
                }
            }
            StatusCode::OK if ranged => return Err(Stop::Whole(response)),
            StatusCode::OK => {}
            StatusCode::BAD_REQUEST | StatusCode::RANGE_NOT_SATISFIABLE if ranged => {
                return Err(Stop::RefusedRange);
            }
            status
                if status.is_server_error()
                    || status == StatusCode::TOO_MANY_REQUESTS
                    || status == StatusCode::REQUEST_TIMEOUT =>
            {
                return Err(Stop::Lost(unavailable(status)));
            }
            status => return Err(Stop::Final(unavailable(status))),
        }
        Ok(response)
    }

    async fn fetch_parts(&self, parts: &mut [Range<u64>], limit: usize) -> Result<(), Stop> {
        let mut missing = parts.iter_mut().filter(|part| !part.is_empty());
        let Some(first) = missing.next() else {
            return Ok(());
        };
        // Wait only for the first headers. A server ignoring Range sends just
        // one copy, and a slow first body never holds up the other requests.
        let response = self.request(first).await?;
        let started = std::iter::once((first, Some(response)));
        let pending = missing.map(|part| (part, None));
        // Dropping this future stops every request. Each range remembers exactly
        // which bytes are still missing, even if a later part finished first.
        stream::iter(started.chain(pending).map(Ok))
            .try_for_each_concurrent(limit, |(part, response)| async move {
                let response = match response {
                    Some(response) => response,
                    None => self.request(part).await?,
                };
                self.read(response, part).await
            })
            .await
    }

    async fn run(&self, part_size: u64) -> Result<(), Problem> {
        let size = self.package.size;
        let mut parts: Vec<_> = (0..size)
            .step_by(part_size as usize)
            .map(|start| start..size.min(start + part_size))
            .collect();
        let mut failures = 0;
        let mut before = 0;
        let mut limit = MAX_REQUESTS;
        let mut result = self.fetch_parts(&mut parts, limit).await;
        loop {
            match result {
                Ok(()) => return Ok(()),
                Err(Stop::Final(problem)) => return Err(problem),
                Err(fallback @ (Stop::Whole(_) | Stop::RefusedRange)) => {
                    self.output.borrow_mut().restart(self.tx)?;
                    parts.truncate(1);
                    parts[0] = 0..size;
                    if let Stop::Whole(response) = fallback {
                        result = self.read(response, &mut parts[0]).await;
                        continue;
                    }
                }
                Err(Stop::Lost(problem)) => {
                    let bytes = self.output.borrow().bytes;
                    failures = if bytes > before { 1 } else { failures + 1 };
                    let Some(delay) = pause(failures, bytes > 0) else {
                        return Err(problem);
                    };
                    // A busy server may be limiting parallel requests. Keep
                    // every received byte and retry one range at a time.
                    if matches!(problem, Problem::Unavailable(_)) {
                        limit = 1;
                    }
                    if bytes > 0 {
                        let _ = self.tx.send(Event::Step(Step::Reconnecting(bytes)));
                    }
                    // Tests do not wait.
                    let second = if cfg!(test) { 0.002 } else { 1. };
                    sleep(delay.mul_f64(second)).await;
                    before = bytes;
                }
            }
            result = self.fetch_parts(&mut parts, limit).await;
        }
    }
}

fn unavailable(status: StatusCode) -> Problem {
    Problem::Unavailable(format!("The server answered {status}"))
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
    download_in_parts(package, path, tx, PART_BYTES).await
}

async fn download_in_parts(
    package: &Package,
    path: &Path,
    tx: &UnboundedSender<Event>,
    part_size: u64,
) -> Result<(), Problem> {
    let client = Client::builder()
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| Problem::Offline(e.to_string()))?;
    let transfer = Download {
        client,
        package,
        tx,
        output: RefCell::new(Partial {
            file: fs::File::create_new(path).map_err(|e| disk(&e))?,
            bytes: 0,
        }),
    };
    tokio::select! {
        biased;
        () = tx.closed() => return Err(Problem::Offline("Setup was stopped".into())),
        result = transfer.run(part_size) => result?,
    }
    transfer
        .output
        .into_inner()
        .file
        .sync_all()
        .map_err(|e| disk(&e))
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
        collections::HashMap,
        io::{BufRead, BufReader},
        net::{TcpListener, TcpStream},
        thread,
        time::Instant,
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

    fn request(listener: &TcpListener) -> (TcpStream, Option<String>) {
        // Bound the wait so a regression to a serial download fails the test.
        listener.set_nonblocking(true).unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        let stream = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < until => {
                    thread::sleep(Duration::from_millis(1));
                }
                Err(e) => panic!("waiting for a download request: {e}"),
            }
        };
        stream.set_nonblocking(false).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let range = BufReader::new(&stream)
            .lines()
            .map_while(Result::ok)
            .take_while(|line| !line.is_empty())
            .filter_map(|line| {
                line.to_ascii_lowercase()
                    .strip_prefix("range: ")
                    .map(str::to_owned)
            })
            .last();
        (stream, range)
    }

    /// Answers one connection per reply. Returns the Range header of each request.
    fn serve(replies: Vec<Vec<u8>>) -> (String, thread::JoinHandle<Vec<Option<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/installer.exe", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            replies
                .into_iter()
                .map(|reply| {
                    let (mut stream, range) = request(&listener);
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

    fn part(body: &[u8], range: Range<usize>) -> Vec<u8> {
        let header = format!(
            "content-range: bytes {}-{}/{}\r\n",
            range.start,
            range.end - 1,
            body.len()
        );
        reply("206 Partial Content", &header, range.len(), &body[range])
    }

    /// What setup does: download, then verify. Also returns the reported steps.
    fn run(package: &Package) -> (Result<(), Problem>, Vec<u8>, Vec<Step>) {
        run_in_parts(package, PART_BYTES)
    }

    fn run_in_parts(
        package: &Package,
        part_size: u64,
    ) -> (Result<(), Problem>, Vec<u8>, Vec<Step>) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("installer.exe");
        let (tx, mut rx) = unbounded_channel();
        let result = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(download_in_parts(package, &path, &tx, part_size))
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
    fn four_ranges_download_together_and_finish_out_of_order() {
        const MB: usize = 1_000_000;
        let mut body = Vec::new();
        for n in 0..5 {
            body.extend(std::iter::repeat_n(n, MB));
        }
        body.truncate(5 * MB - 31);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let package = package(url, &body);
        let server = thread::spawn(move || {
            let (mut first, range) = request(&listener);
            assert_eq!(range.as_deref(), Some("bytes=0-999999"));
            first.write_all(&part(&body, 0..MB)).unwrap();
            // Withhold every reply until all four requests have arrived.
            let mut pending = HashMap::new();
            for _ in 0..4 {
                let (stream, range) = request(&listener);
                pending.insert(range.unwrap(), stream);
            }
            for start in (1..=4).rev().map(|i| i * MB) {
                let end = body.len().min(start + MB);
                let range = if end == body.len() {
                    format!("bytes={start}-")
                } else {
                    format!("bytes={start}-{}", end - 1)
                };
                let mut stream = pending.remove(&range).unwrap();
                stream.write_all(&part(&body, start..end)).unwrap();
            }
            body
        });
        let (result, file, steps) = run_in_parts(&package, MB as u64);
        result.unwrap();
        assert_eq!(file, server.join().unwrap());
        assert_eq!(steps.len(), 4);
        for (i, step) in steps.iter().enumerate() {
            let Step::Downloading(bytes) = step else {
                panic!("{step:?}")
            };
            assert_eq!(*bytes / MB as u64, i as u64 + 1);
        }
    }

    #[test]
    fn ignoring_or_refusing_the_first_range_uses_one_whole_download() {
        let whole = reply("200 OK", "", BODY.len(), BODY);
        let (url, server) = serve(vec![whole.clone()]);
        run_in_parts(&package(url, BODY), 5).0.unwrap();
        assert_eq!(server.join().unwrap(), [Some("bytes=0-4".into())]);

        let (url, server) = serve(vec![reply("416 Range Not Satisfiable", "", 0, b""), whole]);
        run_in_parts(&package(url, BODY), 5).0.unwrap();
        assert_eq!(server.join().unwrap(), [Some("bytes=0-4".into()), None]);
    }

    #[test]
    fn a_dropped_part_only_requests_its_missing_bytes() {
        let mut interrupted = part(BODY, 12..24);
        interrupted.truncate(interrupted.len() - 6);
        let (url, server) = serve(vec![part(BODY, 0..12), interrupted, part(BODY, 18..24)]);
        let (result, file, steps) = run_in_parts(&package(url, BODY), 12);
        result.unwrap();
        assert_eq!(file, BODY);
        assert_eq!(steps, [Step::Reconnecting(18)]);
        assert_eq!(
            server.join().unwrap(),
            ["bytes=0-11", "bytes=12-", "bytes=18-"].map(|s| Some(s.to_owned()))
        );
    }

    #[test]
    fn a_rate_limit_keeps_finished_parts_and_retries_one_at_a_time() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            let (mut first, _) = request(&listener);
            first.write_all(&part(BODY, 0..8)).unwrap();
            let (mut busy, _) = request(&listener);
            let _also_pending = request(&listener);
            busy.write_all(&reply("429 Too Many Requests", "", 0, b""))
                .unwrap();

            let (mut next, range) = request(&listener);
            assert_eq!(range.as_deref(), Some("bytes=8-15"));
            next.write_all(&reply(
                "206 Partial Content",
                "content-range: bytes 8-15/24\r\n",
                8,
                b"",
            ))
            .unwrap();
            // The last request must wait for this one to finish.
            thread::sleep(Duration::from_millis(100));
            assert_eq!(
                listener.accept().unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
            next.write_all(&BODY[8..16]).unwrap();
            let (mut last, range) = request(&listener);
            assert_eq!(range.as_deref(), Some("bytes=16-"));
            last.write_all(&part(BODY, 16..24)).unwrap();
        });
        let (result, file, steps) = run_in_parts(&package(url, BODY), 8);
        server.join().unwrap();
        result.unwrap();
        assert_eq!(file, BODY);
        assert_eq!(steps, [Step::Reconnecting(8)]);
    }

    #[test]
    fn a_whole_response_after_a_partial_one_replaces_the_file() {
        let (url, server) = serve(vec![
            part(BODY, 0..12),
            reply("200 OK", "", BODY.len(), BODY),
        ]);
        let (result, file, steps) = run_in_parts(&package(url, BODY), 12);
        result.unwrap();
        assert_eq!(file, BODY);
        assert_eq!(steps, [Step::Downloading(0)]);
        server.join().unwrap();
    }

    #[test]
    fn a_range_must_match_the_requested_start_end_and_package_size() {
        for headers in [
            "",
            "content-range: bytes 1-5/24\r\n",
            "content-range: bytes 0-5/24\r\n",
            "content-range: bytes 0-4/25\r\n",
        ] {
            let (url, server) = serve(vec![reply("206 Partial Content", headers, 5, &BODY[..5])]);
            let (result, file, _) = run_in_parts(&package(url, BODY), 5);
            assert!(matches!(result, Err(Problem::Damaged)));
            assert!(file.is_empty());
            server.join().unwrap();
        }
        for response in [
            reply("206 Partial Content", "content-range: bytes 0-4/24\r\n", 6, &BODY[..6]),
            // Even without Content-Length the body cannot spill into the next part.
            b"HTTP/1.1 206 Partial Content\r\ncontent-range: bytes 0-4/24\r\nconnection: close\r\n\r\nlonger".to_vec(),
        ] {
            let (url, server) = serve(vec![response]);
            let (result, file, _) = run_in_parts(&package(url, BODY), 5);
            assert!(matches!(result, Err(Problem::Damaged)));
            assert!(file.len() <= 5);
            server.join().unwrap();
        }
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
    fn four_stalled_ranges_start_after_the_first_headers_and_cancel_together() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("installer.exe");
        let (tx, rx) = unbounded_channel();
        let worker = thread::spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(download_in_parts(&package(url, BODY), &path, &tx, 4))
        });
        let (mut first, _) = request(&listener);
        first
            .write_all(&reply(
                "206 Partial Content",
                "content-range: bytes 0-3/24\r\n",
                4,
                b"",
            ))
            .unwrap();
        let _pending = [request(&listener), request(&listener), request(&listener)];
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        let stopped = Instant::now();
        drop(rx);
        assert!(matches!(worker.join().unwrap(), Err(Problem::Offline(_))));
        assert!(stopped.elapsed() < Duration::from_secs(5));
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
