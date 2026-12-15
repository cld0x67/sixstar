//! A local HTTP server whose files each test puts itself.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;

pub(crate) struct Server {
    door: SocketAddr,
    files: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
    redirects: Arc<Mutex<BTreeMap<String, String>>>,
    requests: Arc<Mutex<Vec<(String, String)>>>,
}

impl Server {
    pub(crate) fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind a local port");
        let door = listener.local_addr().expect("the local address");
        let files = Arc::new(Mutex::new(BTreeMap::new()));
        let redirects = Arc::new(Mutex::new(BTreeMap::new()));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let served = Arc::clone(&files);
        let moved = Arc::clone(&redirects);
        let noted = Arc::clone(&requests);
        thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.expect("accept a connection");
                let Some((method, path)) = request(&stream) else {
                    continue;
                };
                noted
                    .lock()
                    .expect("request log")
                    .push((method, path.clone()));
                let location = moved.lock().expect("redirects").get(&path).cloned();
                let body = served.lock().expect("served files").get(&path).cloned();
                if let Err(_gone) = answer(&mut stream, body.as_deref(), location.as_deref()) {}
                if let Err(_gone) = stream.shutdown(Shutdown::Both) {}
            }
        });
        Self {
            door,
            files,
            redirects,
            requests,
        }
    }

    pub(crate) fn door(&self) -> SocketAddr {
        self.door
    }

    pub(crate) fn put(&self, path: &str, bytes: &[u8]) {
        self.files
            .lock()
            .expect("served files")
            .insert(path.to_owned(), bytes.to_vec());
    }

    pub(crate) fn redirect(&self, from: &str, to: &str) {
        self.redirects
            .lock()
            .expect("redirects")
            .insert(from.to_owned(), to.to_owned());
    }

    pub(crate) fn remove(&self, path: &str) {
        if self
            .files
            .lock()
            .expect("served files")
            .remove(path)
            .is_some()
        {}
    }

    pub(crate) fn requests(&self) -> Vec<(String, String)> {
        self.requests.lock().expect("request log").clone()
    }
}

fn request(stream: &TcpStream) -> Option<(String, String)> {
    let mut lines = BufReader::new(stream).lines();
    let first = lines.next()?.ok()?;
    let mut parts = first.split(' ');
    let method = parts.next()?.to_owned();
    let path = parts.next()?.to_owned();
    for line in lines {
        if line.ok()?.is_empty() {
            return Some((method, path));
        }
    }
    None
}

fn answer(
    stream: &mut TcpStream,
    body: Option<&[u8]>,
    location: Option<&str>,
) -> std::io::Result<()> {
    if let Some(location) = location {
        write!(
            stream,
            "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )?;
        return stream.flush();
    }
    match body {
        Some(bytes) => {
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                bytes.len()
            )?;
            stream.write_all(bytes)?;
        }
        None => write!(
            stream,
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )?,
    }
    stream.flush()
}
