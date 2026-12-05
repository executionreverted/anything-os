//! Tests only: a tiny Ollama on the loopback address. Each route answers a method and path with a
//! status and a body (newline-delimited JSON for the streams, sent whole); every request it gets is
//! kept (method, path, body) so a test can check what was sent. One request per connection.
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

pub struct Route {
    pub method: &'static str,
    pub path: String,
    pub status: u16,
    pub body: String,
}

pub fn route(method: &'static str, path: &str, status: u16, body: &str) -> Route {
    Route { method, path: path.to_string(), status, body: body.to_string() }
}

pub struct Mock {
    pub base: String,
    pub seen: Arc<Mutex<Vec<(String, String, Vec<u8>)>>>,
}

impl Mock {
    /// The body of the first request to `path`, as text.
    pub fn body_of(&self, path: &str) -> Option<String> {
        self.seen.lock().unwrap().iter().find(|r| r.1 == path).map(|r| String::from_utf8_lossy(&r.2).into_owned())
    }

    pub fn requests(&self) -> Vec<(String, String)> {
        self.seen.lock().unwrap().iter().map(|r| (r.0.clone(), r.1.clone())).collect()
    }
}

pub fn serve(routes: Vec<Route>) -> Mock {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut r = BufReader::new(stream.try_clone().unwrap());
            let mut first = String::new();
            if r.read_line(&mut first).is_err() {
                continue;
            }
            let mut parts = first.split_whitespace();
            let (method, path) = (parts.next().unwrap_or("").to_string(), parts.next().unwrap_or("").to_string());
            let mut len = 0usize;
            loop {
                let mut h = String::new();
                if r.read_line(&mut h).is_err() || h.trim().is_empty() {
                    break;
                }
                if let Some((k, v)) = h.split_once(':') {
                    if k.eq_ignore_ascii_case("content-length") {
                        len = v.trim().parse().unwrap_or(0);
                    }
                }
            }
            let mut body = vec![0; len];
            let _ = r.read_exact(&mut body);
            log.lock().unwrap().push((method.clone(), path.clone(), body));
            let (status, text) = routes.iter().find(|x| x.method == method && x.path == path).map_or((404, r#"{"error":"not found"}"#.to_string()), |x| (x.status, x.body.clone()));
            let reply = format!("HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}", text.len());
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    Mock { base, seen }
}
