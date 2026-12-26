//! A small HTTP client that can only reach this computer. It reads no proxy settings and
//! follows no redirects, and every call has a deadline and a size limit.
use std::{
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpStream},
    time::{Duration, Instant},
};

#[derive(Debug, Clone, PartialEq)]
pub enum Fault {
    /// No connection was made, so nothing was sent.
    Never,
    /// Something may have been received.
    Unclear(String),
    /// The reply is larger than allowed.
    TooLarge,
    /// The caller asked to stop.
    Stopped,
}

fn unclear(e: impl ToString) -> Fault {
    Fault::Unclear(e.to_string())
}

pub struct Limits<'a> {
    /// For the whole call.
    pub total: Duration,
    /// Between two pieces of the reply.
    pub quiet: Duration,
    pub bytes: u64,
    pub stop: &'a dyn Fn() -> bool,
}

pub struct Ask<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub kind: &'a str,
    pub body: &'a [u8],
}

struct Wire<'a> {
    stream: TcpStream,
    end: Instant,
    limits: &'a Limits<'a>,
    held: Vec<u8>,
    at: usize,
}

impl Wire<'_> {
    /// More bytes, or false at the end of the stream.
    fn fill(&mut self) -> Result<bool, Fault> {
        self.held.drain(..self.at);
        self.at = 0;
        let quiet = Instant::now() + self.limits.quiet;
        let mut block = [0u8; 65536];
        loop {
            if (self.limits.stop)() {
                return Err(Fault::Stopped);
            }
            let left = quiet.min(self.end).saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(unclear("no answer in time"));
            }
            // Short waits, so stopping never takes long.
            self.stream.set_read_timeout(Some(left.min(Duration::from_millis(250)))).map_err(unclear)?;
            match self.stream.read(&mut block) {
                Ok(0) => return Ok(false),
                Ok(n) => {
                    self.held.extend_from_slice(&block[..n]);
                    return Ok(true);
                }
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut | std::io::ErrorKind::Interrupted) => {}
                Err(e) => return Err(unclear(e)),
            }
        }
    }

    fn line(&mut self) -> Result<String, Fault> {
        loop {
            if let Some(n) = self.held[self.at..].iter().position(|b| *b == b'\n') {
                let line = String::from_utf8_lossy(&self.held[self.at..self.at + n]).trim_end().to_owned();
                self.at += n + 1;
                return Ok(line);
            }
            if self.held.len() - self.at > 65536 || !self.fill()? {
                return Err(unclear("the reply cannot be read"));
            }
        }
    }

    /// Pass on `want` bytes, or everything up to the end of the stream.
    fn copy(&mut self, want: Option<u64>, seen: &mut u64, out: &mut dyn Write) -> Result<(), Fault> {
        let mut left = want.unwrap_or(u64::MAX);
        while left > 0 {
            if self.at == self.held.len() && !self.fill()? {
                return if want.is_none() { Ok(()) } else { Err(unclear("the connection closed before the end")) };
            }
            let n = ((self.held.len() - self.at) as u64).min(left) as usize;
            *seen += n as u64;
            if *seen > self.limits.bytes {
                return Err(Fault::TooLarge);
            }
            out.write_all(&self.held[self.at..self.at + n]).map_err(|e| Fault::Unclear(format!("cannot save: {e}")))?;
            self.at += n;
            left -= n as u64;
        }
        Ok(())
    }
}

/// Send one request to 127.0.0.1 and pass the body of its reply to `out`. Returns the status.
pub fn send(port: u16, ask: &Ask, limits: &Limits, out: &mut dyn Write) -> Result<u16, Fault> {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let stream = TcpStream::connect_timeout(&address, limits.total.min(Duration::from_secs(3))).map_err(|_| Fault::Never)?;
    let end = Instant::now() + limits.total;
    stream.set_write_timeout(Some(limits.quiet)).map_err(|_| Fault::Never)?;
    let _ = stream.set_nodelay(true);
    let mut head = format!("{} {} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAccept: */*\r\nConnection: close\r\n", ask.method, ask.path);
    if ask.method != "GET" {
        head += &format!("Content-Type: {}\r\nContent-Length: {}\r\n", ask.kind, ask.body.len());
    }
    head += "\r\n";
    let mut wire = Wire { stream, end, limits, held: Vec::new(), at: 0 };
    let wrote = wire.stream.write_all(head.as_bytes()).and_then(|_| wire.stream.write_all(ask.body));
    // A server may refuse early and stop reading. Its answer still counts.
    let first = match wire.line() {
        Ok(l) => l,
        Err(e) => return Err(wrote.err().map_or(e, unclear)),
    };
    let status: u16 = first.strip_prefix("HTTP/1.").and_then(|l| l.split(' ').nth(1)).and_then(|s| s.parse().ok()).ok_or_else(|| unclear("the reply is not HTTP"))?;
    let (mut length, mut chunked) = (None, false);
    loop {
        let line = wire.line()?;
        if line.is_empty() {
            break;
        }
        let (name, value) = line.split_once(':').unwrap_or((&line, ""));
        match name.to_ascii_lowercase().as_str() {
            "content-length" => length = Some(value.trim().parse::<u64>().map_err(|_| unclear("the reply has a false length"))?),
            "transfer-encoding" => chunked = value.to_ascii_lowercase().contains("chunked"),
            _ => {}
        }
    }
    if length.is_some_and(|n| n > limits.bytes) {
        return Err(Fault::TooLarge);
    }
    let mut seen = 0;
    if !chunked {
        wire.copy(length, &mut seen, out)?;
        return Ok(status);
    }
    loop {
        let size = wire.line()?;
        let n = u64::from_str_radix(size.split(';').next().unwrap_or("").trim(), 16).map_err(|_| unclear("the reply cannot be read"))?;
        if n == 0 {
            return Ok(status);
        }
        wire.copy(Some(n), &mut seen, out)?;
        wire.line()?;
    }
}

/// For names in an address.
pub fn escape(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}
