//! What a browser sees while the database opens: the loading screen. Everything else that is asked meanwhile is
//! kept and answered afterwards.
use super::*;
use std::sync::{
    Arc,
    atomic::AtomicBool,
};
use server::{Request, Server};

/// Requests that wait for the database.
const MOST: usize = 64;
pub struct Greeter {
    ready: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<Vec<Request>>>,
}
impl Greeter {
    pub fn start(server: &Arc<Server>) -> Self {
        let (server, ready) = (server.clone(), Arc::new(AtomicBool::new(false)));
        let done = ready.clone();
        let thread = std::thread::spawn(move || {
            let mut kept = vec![];
            while !done.load(Ordering::Acquire) {
                match server.recv_timeout(Duration::from_millis(50)) {
                    Some(r) if wants_page(&r) => drop(r.respond(page())),
                    Some(r) if kept.len() < MOST => kept.push(r),
                    // Whoever asks can come back.
                    Some(r) => drop(r.respond(Response::empty(503).with_header(Header::from_bytes("Retry-After", "2").unwrap()))),
                    None => {}
                }
            }
            kept
        });
        Self { ready, thread: Some(thread) }
    }
    /// Stops, and hands over the requests that wait for an answer.
    pub fn finish(mut self) -> Vec<Request> {
        self.ready.store(true, Ordering::Release);
        self.thread.take().and_then(|t| t.join().ok()).unwrap_or_default()
    }
}
/// A failed start ends the thread as well.
impl Drop for Greeter {
    fn drop(&mut self) {
        self.ready.store(true, Ordering::Release);
    }
}
/// Whether somebody opened a page, rather than a program or a script asking for something.
fn wants_page(r: &Request) -> bool {
    r.method() == &Method::Get
        && r.headers().iter().any(|h| h.field.equiv("Accept") && h.value.as_str().to_ascii_lowercase().contains("text/html"))
}
/// It says nothing about this Slayarr, so it needs no sign-in.
fn page() -> Response<std::io::Cursor<Vec<u8>>> {
    let html = include_str!("starting.html")
        .replace("/*STYLE*/", include_str!("style.css"))
        .replace("<!--SWORD-->", include_str!("hero.svg"))
        .replace("/*LOADING*/", include_str!("loading.js"));
    let policy = server::policy(&html);
    let mut response = Response::from_string(html).with_status_code(503);
    for (name, value) in [
        ("Content-Type", "text/html; charset=utf-8"),
        ("Cache-Control", "no-store"),
        ("Retry-After", "2"),
    ] {
        response.add_header(Header::from_bytes(name, value).unwrap());
    }
    response.add_header(policy);
    response
}
