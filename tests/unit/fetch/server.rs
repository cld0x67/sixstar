//! A local HTTP server whose answers each test writes itself.

use std::io::{self, BufRead, BufReader, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Instant;

#[derive(Debug, Clone)]
pub(super) struct Request {
    pub(super) path: String,
    /// The first byte asked for, when a part was asked for.
    pub(super) from: Option<usize>,
    pub(super) if_range: Option<String>,
    pub(super) all: String,
    pub(super) at: Instant,
}

pub(super) struct Server {
    pub(super) door: SocketAddr,
    requests: Arc<Mutex<Vec<Request>>>,
}

impl Server {
    /// Answers each request with `answer`, which also gets the number of requests before it. The
    /// connection is closed afterwards.
    pub(super) fn start(
        answer: impl Fn(usize, &Request, &mut TcpStream) -> io::Result<()> + Send + Sync + 'static,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind a local port");
        let door = listener.local_addr().expect("the local address");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&requests);
        let answer = Arc::new(answer);
        thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.expect("accept a connection");
                let Some(request) = read_request(&stream) else {
                    continue;
                };
                let number = {
                    let mut log = log.lock().expect("the request log");
                    log.push(request.clone());
                    log.len() - 1
                };
                let answer = Arc::clone(&answer);
                thread::spawn(move || {
                    // A client that has gone away is part of many tests.
                    if let Err(_gone) = answer(number, &request, &mut stream) {}
                    if let Err(_gone) = stream.shutdown(Shutdown::Both) {}
                });
            }
        });
        Self { door, requests }
    }

    /// A server that gives this file and knows how to go on in the middle of it.
    pub(super) fn of(file: &[u8]) -> Self {
        let file = file.to_vec();
        Self::start(move |_, request, stream| send_file(stream, request, &file, "\"v1\"", None))
    }

    pub(super) fn address(&self, path: &str) -> String {
        format!("http://{}/{path}", self.door)
    }

    pub(super) fn requests(&self) -> Vec<Request> {
        self.requests.lock().expect("the request log").clone()
    }

    /// The first byte of each request, in order.
    pub(super) fn starts(&self) -> Vec<usize> {
        self.requests()
            .iter()
            .map(|request| request.from.unwrap_or(0))
            .collect()
    }
}

fn read_request(stream: &TcpStream) -> Option<Request> {
    let mut lines = BufReader::new(stream).lines();
    let first = lines.next()?.ok()?;
    let mut request = Request {
        path: first.split(' ').nth(1)?.to_owned(),
        from: None,
        if_range: None,
        all: first,
        at: Instant::now(),
    };
    for line in lines {
        let line = line.ok()?;
        if line.is_empty() {
            return Some(request);
        }
        request.all.push('\n');
        request.all.push_str(&line);
        let (name, value) = line.split_once(": ")?;
        match name.to_ascii_lowercase().as_str() {
            "range" => {
                let from = value.strip_prefix("bytes=")?.strip_suffix('-')?;
                request.from = Some(from.parse().ok()?);
            }
            "if-range" => request.if_range = Some(value.to_owned()),
            _ => {}
        }
    }
    None
}

pub(super) fn head(stream: &mut TcpStream, status: &str, headers: &str) -> io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nConnection: close\r\n{headers}\r\n"
    )
}

/// Answers as a file server does: a part when one is asked for and the file is still the same one.
/// With a `cut`, the connection ends after that many bytes of the body.
pub(super) fn send_file(
    stream: &mut TcpStream,
    request: &Request,
    file: &[u8],
    etag: &str,
    cut: Option<usize>,
) -> io::Result<()> {
    let same = request
        .if_range
        .as_deref()
        .is_none_or(|asked| asked == etag);
    let body = match request.from {
        Some(from) if same && from >= file.len() => {
            return head(stream, "416 Range Not Satisfiable", "Content-Length: 0\r\n");
        }
        Some(from) if same => {
            let (length, last, size) = (file.len() - from, file.len() - 1, file.len());
            head(
                stream,
                "206 Partial Content",
                &format!(
                    "Content-Length: {length}\r\nContent-Range: bytes {from}-{last}/{size}\r\n\
                     ETag: {etag}\r\n"
                ),
            )?;
            &file[from..]
        }
        _ => {
            let length = file.len();
            head(
                stream,
                "200 OK",
                &format!("Content-Length: {length}\r\nETag: {etag}\r\n"),
            )?;
            file
        }
    };
    stream.write_all(&body[..cut.unwrap_or(body.len()).min(body.len())])
}

/// Answers with the whole file, without a word about its version, whatever was asked for.
pub(super) fn send_whole(stream: &mut TcpStream, file: &[u8]) -> io::Result<()> {
    head(
        stream,
        "200 OK",
        &format!("Content-Length: {}\r\n", file.len()),
    )?;
    stream.write_all(file)
}

/// Sends a body in chunks, so that no header names its size.
pub(super) fn send_chunked(stream: &mut TcpStream, pieces: &[&[u8]]) -> io::Result<()> {
    head(stream, "200 OK", "Transfer-Encoding: chunked\r\n")?;
    for piece in pieces {
        write!(stream, "{:x}\r\n", piece.len())?;
        stream.write_all(piece)?;
        stream.write_all(b"\r\n")?;
    }
    stream.write_all(b"0\r\n\r\n")
}
