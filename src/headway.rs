//! How far the import of a Radarr or Sonarr is, for the web page. Only one runs at a time.
//! Work is counted in the milliseconds it usually takes, and the time left follows from how long it really took so far.
use super::*;
use std::{
    sync::{LazyLock, Mutex, MutexGuard},
    thread::ThreadId,
    time::Instant,
};

/// One request to a running server. They are at least this far apart.
pub const REQUEST: f64 = 250.0;
pub const SETTINGS: f64 = 500.0;
pub const FILM: f64 = 4.0;
pub const SHOW: f64 = 40.0;
pub const PAST: f64 = 0.5;

#[derive(Default)]
struct State {
    /// The thread that imports. Others may look at a server meanwhile, which is not counted.
    owner: Option<ThreadId>,
    /// Counts imports, so that a page knows its own.
    number: u64,
    started: Option<Instant>,
    step: String,
    done: f64,
    total: f64,
    /// The bar never goes back, even when there turns out to be more to do.
    shown: f64,
    result: Value,
    error: String,
}
static STATE: LazyLock<Mutex<State>> = LazyLock::new(Default::default);
fn state() -> MutexGuard<'static, State> {
    // Numbers for a bar are fine to read after a failure elsewhere.
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}
struct Running;
impl Drop for Running {
    fn drop(&mut self) {
        state().owner = None;
    }
}
/// Runs an import, and keeps its result for a page whose own request was cut off.
pub fn follow(work: impl FnOnce() -> Result<Value>) -> Result<Value> {
    let running = {
        let mut s = state();
        ensure!(s.owner.is_none(), "An import is already running. Wait until it is done");
        *s = State { owner: Some(std::thread::current().id()), number: s.number + 1, started: Some(Instant::now()), step: "Starting".into(), ..State::default() };
        Running
    };
    let result = work();
    {
        let mut s = state();
        match &result {
            Ok(v) => s.result = v.clone(),
            Err(e) => s.error = e.to_string(),
        }
    }
    drop(running);
    result
}
fn change(f: impl FnOnce(&mut State)) {
    let mut s = state();
    if s.owner == Some(std::thread::current().id()) {
        f(&mut s);
    }
}
pub fn step(text: impl Into<String>) {
    change(|s| s.step = text.into());
}
/// There is this much more to do.
pub fn expect(work: f64) {
    change(|s| s.total += work);
}
pub fn advance(work: f64) {
    change(|s| s.done += work);
}
/// The seconds left, once enough is done to tell.
fn left(elapsed: f64, done: f64, total: f64) -> Option<u64> {
    (elapsed >= 2.0 && done > 0.0 && done >= total * 0.02).then(|| ((total - done).max(0.0) * elapsed / done).ceil() as u64)
}
pub fn show() -> Value {
    let mut s = state();
    if s.owner.is_none() {
        return json!({"number":s.number,"running":false,"result":s.result,"error":s.error});
    }
    let share = if s.total > 0.0 { (100.0 * s.done / s.total).min(99.0) } else { 0.0 };
    s.shown = s.shown.max(share);
    let elapsed = s.started.map_or(0.0, |t| t.elapsed().as_secs_f64());
    json!({"number":s.number,"running":true,"step":s.step,"percent":s.shown.floor(),"left":left(elapsed, s.done, s.total)})
}

#[test]
fn the_time_left_follows_the_pace_so_far() {
    assert_eq!(left(1.0, 50.0, 100.0), None, "too early to tell");
    assert_eq!(left(10.0, 1.0, 100.0), None, "too little to tell");
    assert_eq!(left(10.0, 25.0, 100.0), Some(30));
    assert_eq!(left(10.0, 100.0, 100.0), Some(0));
    assert_eq!(left(10.0, 120.0, 100.0), Some(0));
}
#[test]
fn only_the_importing_thread_moves_the_bar() {
    let done = follow(|| {
        expect(100.0);
        advance(50.0);
        std::thread::spawn(|| advance(40.0)).join().unwrap();
        assert!(follow(|| Ok(Value::Null)).is_err(), "one at a time");
        assert_eq!(show()["percent"], 50.0);
        expect(900.0);
        assert_eq!(show()["percent"], 50.0, "it never goes back");
        Ok(json!(1))
    });
    assert_eq!(done.unwrap(), 1);
    let after = show();
    assert_eq!((&after["running"], &after["result"]), (&json!(false), &json!(1)));
    assert!(follow(|| bail!("Broken")).is_err());
    assert_eq!(show()["error"], "Broken");
}
