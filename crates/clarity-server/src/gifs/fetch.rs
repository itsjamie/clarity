//! Asks the provider, within limits that keep it and this server safe.

use reqwest::{StatusCode, redirect::Policy};
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// Most requests under way at once.
const TOGETHER: usize = 16;

/// Why there is no answer. It says nothing about what was asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Failure {
    /// Others took all turns or all the room. The provider was not asked.
    Busy,
    /// The provider has no such thing.
    Missing,
    /// It is larger than anybody may load.
    TooLarge,
    /// The provider gave no answer, or none that is any use.
    Unavailable,
}

// The error holds the address and with it the words of a search.
impl From<reqwest::Error> for Failure {
    fn from(_: reqwest::Error) -> Self {
        Self::Unavailable
    }
}

/// What the provider sent. It takes room until nobody holds it any more, so
/// people who are slow to read it, or never do, cannot fill the memory.
pub(super) struct Content {
    bytes: Vec<u8>,
    _room: OwnedSemaphorePermit,
}

impl AsRef<[u8]> for Content {
    fn as_ref(&self) -> &[u8] {
        &self.bytes
    }
}

pub(super) struct Limits {
    /// To wait for others.
    pub turn: Duration,
    /// To connect, encryption included.
    pub connect: Duration,
    /// From connecting to the last byte.
    pub total: Duration,
    /// Bytes of all answers in memory. A full cache leaves enough for the
    /// largest picture in every turn.
    pub room: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            turn: Duration::from_secs(10),
            connect: Duration::from_secs(5),
            total: Duration::from_secs(20),
            room: 192 * 1024 * 1024,
        }
    }
}

pub(super) struct Fetcher {
    /// None when the certificates of this machine cannot be used.
    client: Option<reqwest::Client>,
    turns: Semaphore,
    turn: Duration,
    room: Arc<Semaphore>,
    requests: AtomicU64,
}

impl Fetcher {
    pub fn new(limits: &Limits) -> Self {
        let client = reqwest::Client::builder()
            .user_agent("clarity-server")
            .no_proxy()
            .redirect(Policy::none())
            .connect_timeout(limits.connect)
            .timeout(limits.total)
            .build();
        Self {
            client: client.ok(),
            turns: Semaphore::new(TOGETHER),
            turn: limits.turn,
            room: Arc::new(Semaphore::new(limits.room)),
            requests: AtomicU64::new(0),
        }
    }

    pub fn requests(&self) -> u64 {
        self.requests.load(Relaxed)
    }

    /// The whole answer, of at most `most` bytes, and how long the provider
    /// took for it. With the status `missing` it has no such thing.
    pub async fn get(
        &self,
        address: &str,
        most: u32,
        missing: Option<StatusCode>,
    ) -> (Result<Content, Failure>, Duration) {
        let place = async {
            let turn = self.turns.acquire().await.ok()?;
            let room = self.room.clone().acquire_many_owned(most).await.ok()?;
            Some((turn, room))
        };
        let Ok(Some((_turn, room))) = tokio::time::timeout(self.turn, place).await else {
            return (Err(Failure::Busy), Duration::ZERO);
        };
        let asked = Instant::now();
        let answer = self.ask(address, room, missing).await;
        (answer, asked.elapsed())
    }

    async fn ask(
        &self,
        address: &str,
        mut room: OwnedSemaphorePermit,
        missing: Option<StatusCode>,
    ) -> Result<Content, Failure> {
        let client = self.client.as_ref().ok_or(Failure::Unavailable)?;
        self.requests.fetch_add(1, Relaxed);
        let mut response = client.get(address).send().await?;
        match response.status() {
            StatusCode::OK => {}
            status if Some(status) == missing => return Err(Failure::Missing),
            _ => return Err(Failure::Unavailable),
        }
        let most = room.num_permits();
        let length = response.content_length();
        if length.is_some_and(|length| length > most as u64) {
            return Err(Failure::TooLarge);
        }
        let mut bytes = Vec::with_capacity(most);
        while let Some(chunk) = response.chunk().await? {
            if bytes.len() + chunk.len() > most {
                return Err(Failure::TooLarge);
            }
            bytes.extend_from_slice(&chunk);
        }
        bytes.shrink_to_fit();
        drop(room.split(most - bytes.len()));
        Ok(Content { bytes, _room: room })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    const SHORT: Duration = Duration::from_millis(300);

    fn fetcher() -> Fetcher {
        Fetcher::new(&Limits::default())
    }

    async fn get(fetcher: &Fetcher, address: &str, most: u32) -> Result<Vec<u8>, Failure> {
        let (content, _) = fetcher.get(address, most, None).await;
        Ok(content?.as_ref().to_vec())
    }

    /// Reads one request from everybody who connects, says `answer` and then
    /// hangs up or stays silent. Returns its address and what it was asked.
    async fn stand_in(
        answer: impl Into<Vec<u8>>,
        stays: bool,
    ) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}/a", listener.local_addr().unwrap());
        let (answer, asked) = (answer.into(), Arc::new(Mutex::new(vec![])));
        let requests = asked.clone();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let (answer, requests) = (answer.clone(), requests.clone());
                tokio::spawn(async move {
                    let mut head = vec![];
                    while !head.ends_with(b"\r\n\r\n") {
                        head.push(stream.read_u8().await?);
                    }
                    let head = String::from_utf8(head).unwrap();
                    requests.lock().unwrap().push(head);
                    stream.write_all(&answer).await?;
                    if stays {
                        std::future::pending::<()>().await;
                    }
                    std::io::Result::Ok(())
                });
            }
        });
        (address, asked)
    }

    /// An answer whose length is only known when it ends.
    fn chunked(bytes: usize) -> Vec<u8> {
        let mut answer = b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n".to_vec();
        for size in [bytes / 2, bytes - bytes / 2] {
            answer.extend(format!("{size:x}\r\n{}\r\n", "x".repeat(size)).as_bytes());
        }
        answer.extend(b"0\r\n\r\n");
        answer
    }

    #[tokio::test]
    async fn a_request_carries_the_question_and_nothing_else() {
        let answer = "HTTP/1.1 200 OK\r\nset-cookie: who=mara\r\ncontent-length: 2\r\n\r\nok";
        let (address, asked) = stand_in(answer, false).await;
        let fetcher = fetcher();
        for _ in 0..2 {
            let question = format!("{address}?q=h%C3%A9y+%26+you&page=1");
            assert_eq!(get(&fetcher, &question, 2).await, Ok(b"ok".to_vec()));
        }
        let host = address.trim_start_matches("http://").trim_end_matches("/a");
        for request in asked.lock().unwrap().iter() {
            let (question, headers) = request.trim_end().split_once("\r\n").unwrap();
            assert_eq!(question, "GET /a?q=h%C3%A9y+%26+you&page=1 HTTP/1.1");
            let mut headers: Vec<_> = headers.split("\r\n").collect();
            headers.sort();
            let host = format!("host: {host}");
            assert_eq!(
                headers,
                ["accept: */*", &host, "user-agent: clarity-server"]
            );
        }
        assert_eq!(fetcher.requests(), 2);
    }

    #[tokio::test]
    async fn only_a_plain_ok_is_an_answer() {
        let missing = Some(StatusCode::NOT_FOUND);
        for (status, missing, failure) in [
            ("404 Not Found", missing, Failure::Missing),
            ("404 Not Found", None, Failure::Unavailable),
            ("204 No Content", missing, Failure::Unavailable),
            ("301 Moved Permanently", missing, Failure::Unavailable),
            ("302 Found", missing, Failure::Unavailable),
            ("307 Temporary Redirect", missing, Failure::Unavailable),
            ("400 Bad Request", missing, Failure::Unavailable),
            ("429 Too Many Requests", missing, Failure::Unavailable),
            ("500 Internal Server Error", missing, Failure::Unavailable),
            ("503 Service Unavailable", missing, Failure::Unavailable),
        ] {
            // Following the redirect would ask a second time.
            let answer = format!("HTTP/1.1 {status}\r\nlocation: /b\r\ncontent-length: 0\r\n\r\n");
            let (address, asked) = stand_in(answer, false).await;
            let (answer, _) = fetcher().get(&address, 9, missing).await;
            assert_eq!(answer.err(), Some(failure), "{status}");
            assert_eq!(asked.lock().unwrap().len(), 1, "{status}");
        }
    }

    #[tokio::test]
    async fn the_size_is_counted_and_not_believed() {
        let fetcher = fetcher();
        let (address, _) = stand_in(chunked(1000), false).await;
        assert_eq!(get(&fetcher, &address, 1000).await, Ok(vec![b'x'; 1000]));
        let too_large = Err(Failure::TooLarge);
        assert_eq!(get(&fetcher, &address, 999).await, too_large);
        // It never ends, so only the count can stop it.
        let mut endless = chunked(1000);
        endless.truncate(endless.len() - 5);
        let (address, _) = stand_in(endless, true).await;
        assert_eq!(get(&fetcher, &address, 999).await, too_large);
        let long = "HTTP/1.1 200 OK\r\ncontent-length: 1000\r\n\r\nxxx";
        let (address, _) = stand_in(long, false).await;
        let cut = Err(Failure::Unavailable);
        assert_eq!(get(&fetcher, &address, 1000).await, cut);
    }

    #[tokio::test]
    async fn what_says_that_it_is_too_large_is_not_loaded() {
        // The rest never comes, and nobody waits for it.
        let start = "HTTP/1.1 200 OK\r\ncontent-length: 1000\r\n\r\nxxx";
        let (address, _) = stand_in(start, true).await;
        let fetcher = fetcher();
        let answer = get(&fetcher, &address, 999);
        let answer = tokio::time::timeout(Duration::from_secs(5), answer).await;
        assert_eq!(answer, Ok(Err(Failure::TooLarge)));
    }

    #[tokio::test]
    async fn an_answer_takes_room_until_nobody_holds_it() {
        let fetcher = Fetcher::new(&Limits {
            turn: SHORT,
            room: 10,
            ..Limits::default()
        });
        let (address, asked) = stand_in(chunked(4), false).await;
        // Six bytes are set aside for an answer, and it keeps four of them.
        let first = fetcher.get(&address, 6, None).await.0.ok().unwrap();
        let second = fetcher.get(&address, 6, None).await.0.ok().unwrap();
        assert_eq!(get(&fetcher, &address, 6).await, Err(Failure::Busy));
        assert_eq!(asked.lock().unwrap().len(), 2);
        drop(first);
        assert_eq!(get(&fetcher, &address, 6).await, Ok(b"xxxx".to_vec()));
        drop(second);
        // An answer that is no use takes none.
        assert_eq!(get(&fetcher, &address, 3).await, Err(Failure::TooLarge));
        assert_eq!(fetcher.room.available_permits(), 10);
    }

    #[tokio::test]
    async fn a_provider_that_stalls_is_given_up() {
        let failure = Err(Failure::Unavailable);
        let slow = Fetcher::new(&Limits {
            total: SHORT,
            ..Limits::default()
        });
        for start in [
            "",
            "HTTP/1.1 200 OK\r\n",
            "HTTP/1.1 200 OK\r\ncontent-length: 9\r\n\r\nxxx",
        ] {
            let (address, _) = stand_in(start, true).await;
            assert_eq!(get(&slow, &address, 9).await, failure, "{start}");
        }
        // It accepts the connection, but never gets to encryption.
        let unready = Fetcher::new(&Limits {
            connect: SHORT,
            ..Limits::default()
        });
        let (address, _) = stand_in("", true).await;
        let secure = address.replacen("http:", "https:", 1);
        assert_eq!(get(&unready, &secure, 9).await, failure);
    }

    #[tokio::test]
    async fn too_many_at_once_wait_for_their_turn_but_not_for_long() {
        let fetcher = Arc::new(Fetcher::new(&Limits {
            turn: SHORT,
            ..Limits::default()
        }));
        let (silent, _) = stand_in("", true).await;
        let ask = || {
            let (fetcher, address) = (fetcher.clone(), silent.clone());
            tokio::spawn(async move { get(&fetcher, &address, 9).await })
        };
        let first: Vec<_> = (0..TOGETHER).map(|_| ask()).collect();
        while fetcher.requests() < TOGETHER as u64 {
            tokio::task::yield_now().await;
        }
        assert_eq!(ask().await.unwrap(), Err(Failure::Busy));
        assert_eq!(fetcher.requests(), TOGETHER as u64);
        // Whoever goes away leaves the place to the next one.
        let (address, _) = stand_in(chunked(2), false).await;
        let asked = Instant::now();
        let (answer, _) = tokio::join!(fetcher.get(&address, 9, None), async {
            tokio::time::sleep(SHORT / 2).await;
            first[0].abort();
        });
        let ((content, took), waited) = (answer, asked.elapsed());
        assert_eq!(content.ok().unwrap().as_ref(), b"xx");
        // That was not the provider's fault.
        assert!(took <= waited - SHORT / 2, "{took:?} of {waited:?}");
    }

    #[tokio::test]
    async fn without_usable_certificates_nothing_is_asked() {
        let (address, asked) = stand_in(chunked(2), false).await;
        let fetcher = Fetcher {
            client: None,
            ..fetcher()
        };
        let answer = get(&fetcher, &address, 9).await;
        assert_eq!(answer, Err(Failure::Unavailable));
        assert!(asked.lock().unwrap().is_empty());
        assert_eq!(fetcher.requests(), 0);
    }
}
