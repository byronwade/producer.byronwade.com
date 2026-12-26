//! Downloads that carry on where they stopped. Only the configured address and what it redirects to are contacted.
use crate::{
    store::{say, stage},
    Result,
};
use reqwest::{
    blocking::{Client, Response},
    header::{CONTENT_RANGE, CONTENT_TYPE, RANGE},
    redirect::Policy,
    StatusCode, Url,
};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    time::{Duration, Instant},
};

pub struct Web {
    client: Client,
    /// The release list itself came from this PC, which only happens in tests.
    local: bool,
}
pub struct Options {
    pub retries: u32,
    pub bytes_per_second: Option<u64>,
}
pub enum Got {
    All { resumed: u64, attempts: u32 },
    /// The caller asked to stop. What arrived is kept.
    Stopped { bytes: u64 },
}

fn on_this_pc(url: &Url) -> bool {
    matches!(url.host_str(), Some("127.0.0.1" | "[::1]"))
}
fn allowed(url: &Url, local: bool) -> bool {
    url.username().is_empty() && url.password().is_none() && (url.scheme() == "https" || local && url.scheme() == "http" && on_this_pc(url))
}

impl Web {
    pub fn new(feed: &str, stall: Duration) -> Result<(Self, Url)> {
        let url = Url::parse(feed).map_err(|_| "The update address is not valid")?;
        let local = url.scheme() == "http" && on_this_pc(&url);
        if !allowed(&url, local) || url.query().is_some() || url.fragment().is_some() {
            return Err("The update address must be a plain https address".into());
        }
        let client = Client::builder()
            .user_agent("LogicCut-Studio-Updater")
            // Applies to each wait for data, so a long download is fine but a silent one is not.
            .timeout(stall)
            .connect_timeout(stall)
            .redirect(Policy::custom(move |next| {
                if next.previous().len() > 5 {
                    next.error("too many redirects")
                } else if allowed(next.url(), local) {
                    next.follow()
                } else {
                    next.error("redirect to an address that is not secure")
                }
            }))
            .build()
            .map_err(say("Cannot prepare the download"))?;
        Ok((Self { client, local }, url))
    }

    /// A small file, whole.
    pub fn small(&self, url: Url, limit: u64) -> Result<Vec<u8>> {
        let response = self.client.get(url).send().map_err(offline)?;
        if response.status() != StatusCode::OK {
            return Err(answer(response.status()));
        }
        let (mut data, begin) = (Vec::new(), Instant::now());
        let mut body = response.take(limit + 1);
        let mut buffer = [0; 1 << 14];
        loop {
            match body.read(&mut buffer).map_err(offline)? {
                0 => break,
                n => data.extend_from_slice(&buffer[..n]),
            }
            if begin.elapsed() > Duration::from_secs(60) {
                return Err("The release list took too long to arrive".into());
            }
        }
        if data.len() as u64 > limit {
            return Err("The release list is far too large, so it was refused".into());
        }
        Ok(data)
    }

    fn ask(&self, url: &Url, from: u64) -> reqwest::Result<Response> {
        let request = self.client.get(url.clone());
        if from > 0 { request.header(RANGE, format!("bytes={from}-")) } else { request }.send()
    }

    /// Fill `file` up to exactly `bytes`, going on from what it holds. The caller checks the hash.
    pub fn large(&self, url: &str, file: &mut File, bytes: u64, options: &Options, stop: &mut dyn FnMut() -> bool) -> Result<Got> {
        let url = Url::parse(url).ok().filter(|u| allowed(u, self.local)).ok_or("The release list gives an address that is not secure".to_owned())?;
        let write = say::<std::io::Error>("The download cannot be saved");
        let mut have = file.metadata().map_err(&write)?.len();
        // `most` never goes down, so receiving the same part twice does not count as progress.
        let (resumed, mut most, mut failures, mut attempts) = (have, have, 0, 0);
        let mut looked = Instant::now();
        while have < bytes {
            let wait = if failures > 0 { Duration::from_millis(500 << failures.min(5)) } else { Duration::ZERO };
            let begin = Instant::now();
            loop {
                if stop() {
                    return Ok(Got::Stopped { bytes: have });
                }
                let left = wait.saturating_sub(begin.elapsed());
                if left.is_zero() {
                    break;
                }
                std::thread::sleep(left.min(Duration::from_millis(500)));
            }
            attempts += 1;
            let problem = match self.ask(&url, have) {
                Err(e) => offline(e),
                Ok(response) => {
                    let status = response.status();
                    let page = response.headers().get(CONTENT_TYPE).is_some_and(|t| t.as_bytes().starts_with(b"text/"));
                    let range = response.headers().get(CONTENT_RANGE).and_then(|v| v.to_str().ok()).map(str::to_owned);
                    let start = match status {
                        StatusCode::OK => Some(0),
                        StatusCode::PARTIAL_CONTENT if range == Some(format!("bytes {have}-{}/{bytes}", bytes - 1)) => Some(have),
                        // The server's file is not the one we began with, or it cannot resume.
                        StatusCode::PARTIAL_CONTENT | StatusCode::RANGE_NOT_SATISFIABLE => None,
                        s if s.is_server_error() || s == StatusCode::TOO_MANY_REQUESTS || s == StatusCode::REQUEST_TIMEOUT => Some(u64::MAX),
                        s => return Err(answer(s)),
                    };
                    match start {
                        Some(u64::MAX) => answer(status),
                        None => {
                            have = 0;
                            file.set_len(0).map_err(&write)?;
                            "The server could not continue the download".into()
                        }
                        // Answers like these say nothing about what already arrived, so it stays.
                        Some(_) if page => return Err("The update server sent a web page instead of the update. Try again later.".into()),
                        Some(0) if response.content_length().is_some_and(|n| n != bytes) => {
                            return Err("The update was refused. Its size is not the signed size.".into());
                        }
                        Some(start) => {
                            have = start;
                            file.set_len(have).and_then(|_| file.seek(SeekFrom::Start(have))).map_err(&write)?;
                            match body(response, file, &mut have, bytes, options, &mut looked, stop)? {
                                Some(true) => return Ok(Got::Stopped { bytes: have }),
                                Some(false) => "The connection closed early".into(),
                                None => break,
                            }
                        }
                    }
                }
            };
            // Any real progress earns a fresh set of retries.
            failures = if have >= most + (1 << 20) { 1 } else { failures + 1 };
            most = most.max(have);
            if failures > options.retries {
                return Err(format!("{problem}. What arrived is kept, and the download will continue from there."));
            }
        }
        Ok(Got::All { resumed, attempts })
    }
}

/// None when complete, Some(true) when asked to stop, Some(false) when the connection ended early.
#[allow(clippy::too_many_arguments)]
fn body(mut from: Response, file: &mut File, have: &mut u64, bytes: u64, options: &Options, looked: &mut Instant, stop: &mut dyn FnMut() -> bool) -> Result<Option<bool>> {
    // Small reads under a low limit, so that no single wait is long.
    let size = options.bytes_per_second.map_or(1 << 18, |rate| (rate / 4).clamp(1 << 10, 1 << 18));
    let (mut buffer, begin, first) = (vec![0; size as usize], Instant::now(), *have);
    while *have < bytes {
        let n = match from.read(&mut buffer) {
            Ok(0) | Err(_) => return Ok(Some(false)),
            Ok(n) => n,
        };
        if *have + n as u64 > bytes {
            return Err("The update was refused. It is larger than the signed size.".into());
        }
        file.write_all(&buffer[..n]).map_err(say("The download cannot be saved"))?;
        let half = *have < bytes / 2;
        *have += n as u64;
        if half && *have >= bytes / 2 {
            stage("download-half");
        }
        if let Some(rate) = options.bytes_per_second {
            let due = Duration::from_secs_f64((*have - first) as f64 / rate as f64);
            std::thread::sleep(due.saturating_sub(begin.elapsed()));
        }
        if looked.elapsed() > Duration::from_millis(500) {
            *looked = Instant::now();
            if stop() {
                return Ok(Some(true));
            }
        }
    }
    Ok(None)
}

fn offline(e: impl std::error::Error) -> String {
    let mut text = format!("The update server could not be reached: {e}");
    let mut cause = e.source();
    while let Some(c) = cause {
        text += &format!(": {c}");
        cause = c.source();
    }
    text
}
fn answer(status: StatusCode) -> String {
    format!("The update server answered {status}")
}
