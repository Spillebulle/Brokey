//! Fetching the setup program of a newer release, and holding it to what
//! GitHub says about it.
//!
//! **Brokey does not sign its releases**, so what is promised is what is
//! done: HTTPS for the whole way including redirects, an address taken from
//! GitHub's answer and never built here, and a length and a SHA-256 that must
//! both be the ones GitHub reports.
//!
//! The bytes stay in memory until they have been compared, so a download that
//! breaks off or is not the right one leaves nothing on the disk.
//! [`Checked`]'s fields are private to this module and [`fetch`] is the only
//! thing that makes one, which is what lets [`super::stored`] write, and
//! start, nothing else.

use super::flow::{Stage, percent};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::time::Duration;

/// The largest setup program this reads. The real one is about fifteen
/// megabytes; the bound is for a figure that is wrong.
const MAX_SIZE: u64 = 256 * 1024 * 1024;

/// What is left after every failure here. True because nothing is written
/// before the whole of it has been compared.
pub const LEFT_AS_IT_WAS: &str = "The version you are running was left as it was.";

/// What to fetch and what it has to be.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted {
    /// The release asset's name, for the sentences.
    pub name: String,
    pub url: String,
    pub size: u64,
    /// Lower-case hex.
    pub sha256: String,
}

/// A setup program that arrived whole and is the one GitHub describes.
pub struct Checked {
    bytes: Vec<u8>,
}

impl Checked {
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

/// How a fetch ends when it does not end in a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ended {
    /// The user asked, and nothing was kept.
    Stopped,
    Failed(String),
}

/// The client for it: HTTPS only, redirects included. The timeout is for each
/// wait, not for the whole download, so a slow line is not a failure and a
/// dead one is.
pub fn client() -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .user_agent(crate::http::USER_AGENT)
        // A rehearsal answers on the loopback, without a certificate.
        .https_only(!cfg!(feature = "rehearsal"))
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(30))
        .build()
        .expect("a client with static settings builds")
}

/// Fetch `wanted`, saying which stage it is in and asking before every piece
/// whether to stop.
pub fn fetch(
    client: &reqwest::blocking::Client,
    wanted: &Wanted,
    stop: &dyn Fn() -> bool,
    report: &mut dyn FnMut(Stage),
) -> Result<Checked, Ended> {
    let failed = |why: String| {
        Ended::Failed(format!(
            "Brokey could not download {}: {why}. {LEFT_AS_IT_WAS}",
            wanted.name
        ))
    };
    if wanted.size == 0 || wanted.size > MAX_SIZE {
        return Err(failed(format!(
            "GitHub gives its size as {} bytes, which cannot be right",
            wanted.size
        )));
    }

    report(Stage::Contacting);
    let mut answer = client
        .get(&wanted.url)
        .send()
        .map_err(|e| failed(reason(&e)))?;
    if !answer.status().is_success() {
        return Err(failed(format!("GitHub answered {}", answer.status())));
    }

    let total = wanted.size;
    let mut bytes: Vec<u8> = Vec::with_capacity(total as usize);
    let mut piece = vec![0u8; 64 * 1024];
    let mut said = None;
    loop {
        if stop() {
            return Err(Ended::Stopped);
        }
        // One report for each whole percent: a hundred move a bar, and one
        // for every piece would redraw the page for nothing.
        let received = bytes.len() as u64;
        let reached = percent(received, total);
        if said != Some(reached) {
            said = Some(reached);
            report(Stage::Downloading { received, total });
        }
        let n = answer
            .read(&mut piece)
            .map_err(|_| failed("the connection broke off".to_string()))?;
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&piece[..n]);
        if bytes.len() as u64 > total {
            return Err(failed(
                "more arrived than GitHub says the file holds".to_string(),
            ));
        }
    }
    if stop() {
        return Err(Ended::Stopped);
    }

    report(Stage::Checking);
    if bytes.len() as u64 != total {
        return Err(Ended::Failed(format!(
            "The download of {} is {} bytes where GitHub reported {total}. It has been \
             discarded. {LEFT_AS_IT_WAS}",
            wanted.name,
            bytes.len()
        )));
    }
    if !hex(&Sha256::digest(&bytes)).eq_ignore_ascii_case(&wanted.sha256) {
        return Err(Ended::Failed(format!(
            "The download of {} has another SHA-256 than GitHub reported. It has been \
             discarded. {LEFT_AS_IT_WAS}",
            wanted.name
        )));
    }
    Ok(Checked { bytes })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Why a request failed, without the address reqwest puts in its own words.
fn reason(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        "GitHub did not answer in time".to_string()
    } else if e.is_connect() {
        "GitHub could not be reached".to_string()
    } else {
        "the connection failed".to_string()
    }
}

/// A [`Checked`] for the tests of what is done with one.
#[cfg(all(test, windows))]
pub(super) mod tests_support {
    pub fn checked(bytes: &[u8]) -> super::Checked {
        super::Checked {
            bytes: bytes.to_vec(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::io::Write;
    use std::net::TcpListener;

    /// One answer on the loopback: `head` and then `body`, and then the
    /// connection closes.
    fn answering(head: String, body: Vec<u8>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/setup.exe", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 4096];
            let _ = stream.read(&mut request);
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        });
        address
    }

    fn ok(length: usize) -> String {
        format!("HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n")
    }

    fn wanted(url: String, body: &[u8]) -> Wanted {
        Wanted {
            name: "brokey-setup-0.2.0-x64.exe".into(),
            url,
            size: body.len() as u64,
            sha256: hex(&Sha256::digest(body)),
        }
    }

    fn plain() -> reqwest::blocking::Client {
        reqwest::blocking::Client::builder()
            .no_proxy()
            .build()
            .unwrap()
    }

    fn body() -> Vec<u8> {
        (0..700_000u32).map(|i| (i % 251) as u8).collect()
    }

    fn failure(result: Result<Checked, Ended>) -> String {
        match result {
            Err(Ended::Failed(why)) => why,
            Err(Ended::Stopped) => panic!("stopped, not failed"),
            Ok(_) => panic!("it was accepted"),
        }
    }

    #[test]
    fn a_file_that_is_the_one_described_is_kept_and_its_stages_are_told() {
        let body = body();
        let w = wanted(answering(ok(body.len()), body.clone()), &body);
        let mut stages = Vec::new();
        let got = fetch(&plain(), &w, &|| false, &mut |s| stages.push(s));
        assert_eq!(got.expect("accepted").bytes(), body);
        assert_eq!(stages.first(), Some(&Stage::Contacting));
        assert_eq!(stages.last(), Some(&Stage::Checking));
        let moves = stages.len() - 2;
        assert!((2..=101).contains(&moves), "{moves} reports of a download");
    }

    #[test]
    fn another_file_of_the_same_length_is_thrown_away() {
        let body = body();
        let mut other = body.clone();
        other[1000] ^= 1;
        let w = wanted(answering(ok(other.len()), other), &body);
        let why = failure(fetch(&plain(), &w, &|| false, &mut |_| {}));
        assert!(
            why.contains("another SHA-256 than GitHub reported"),
            "{why}"
        );
        assert!(why.ends_with(LEFT_AS_IT_WAS), "{why}");
    }

    #[test]
    fn a_download_that_breaks_off_is_a_failure() {
        let body = body();
        // The server promises all of it and hangs up half way.
        let w = wanted(answering(ok(body.len()), body[..300_000].to_vec()), &body);
        let why = failure(fetch(&plain(), &w, &|| false, &mut |_| {}));
        assert!(why.contains("the connection broke off. "), "{why}");
        // And one that ends early without having promised more.
        let w = wanted(answering(ok(300_000), body[..300_000].to_vec()), &body);
        let why = failure(fetch(&plain(), &w, &|| false, &mut |_| {}));
        assert!(
            why.contains("300000 bytes where GitHub reported 700000"),
            "{why}"
        );
    }

    #[test]
    fn more_than_was_described_is_a_failure() {
        let body = body();
        let w = wanted(answering(ok(body.len()), body.clone()), &body[..1000]);
        let why = failure(fetch(&plain(), &w, &|| false, &mut |_| {}));
        assert!(why.contains("more arrived"), "{why}");
    }

    #[test]
    fn an_answer_that_is_not_the_file_is_a_failure() {
        let head = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        let w = wanted(answering(head.into(), Vec::new()), b"x");
        let why = failure(fetch(&plain(), &w, &|| false, &mut |_| {}));
        assert!(why.contains("GitHub answered 404"), "{why}");
    }

    #[test]
    fn cancel_stops_it_part_of_the_way() {
        let body = body();
        let w = wanted(answering(ok(body.len()), body.clone()), &body);
        let asked = Cell::new(0);
        let stop = || {
            asked.set(asked.get() + 1);
            asked.get() > 3
        };
        let got = fetch(&plain(), &w, &stop, &mut |_| {});
        assert_eq!(got.err(), Some(Ended::Stopped));
    }

    #[test]
    fn a_size_that_cannot_be_right_is_not_asked_for() {
        for size in [0, MAX_SIZE + 1] {
            let w = Wanted {
                size,
                // Nothing listens here, so a request would say so instead.
                ..wanted("http://127.0.0.1:9/".into(), b"x")
            };
            let why = failure(fetch(&plain(), &w, &|| false, &mut |_| {}));
            assert!(why.contains("cannot be right"), "{why}");
        }
    }

    /// Plain http is refused by the client itself, so a redirect to it is
    /// too.
    #[cfg(not(feature = "rehearsal"))]
    #[test]
    fn nothing_is_fetched_without_https() {
        let body = body();
        let w = wanted(answering(ok(body.len()), body.clone()), &body);
        failure(fetch(&client(), &w, &|| false, &mut |_| {}));
    }
}
