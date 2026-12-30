//! Talks to the Discord app through its local pipe. No library and no internet: each
//! message is an operation number, a length and JSON.

use fastrap_core::log;
use serde_json::{Value, json};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows_sys::Win32::Storage::FileSystem::SECURITY_IDENTIFICATION;
use windows_sys::Win32::System::Pipes::PeekNamedPipe;

pub const PIPE: &str = "discord-ipc";

const HANDSHAKE: u32 = 0;
const FRAME: u32 = 1;
const CLOSE: u32 = 2;
const PING: u32 = 3;
const PONG: u32 = 4;
const SIZE_LIMIT: u32 = 64 * 1024;
const ANSWER_TIME: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// The least time between two updates.
    pub between: Duration,
    /// How long to wait before looking for Discord again.
    pub retry: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self { between: Duration::from_secs(15), retry: Duration::from_secs(10) }
    }
}

/// Keeps Discord showing the latest activity. Dropping it takes the activity down.
pub struct Discord {
    send: Option<Sender<Option<Value>>>,
    thread: Option<JoinHandle<()>>,
}

impl Discord {
    pub fn new(app_id: &str, pipe: &str, timing: Timing) -> Self {
        let (send, wanted) = channel();
        let (app_id, pipe) = (app_id.to_string(), pipe.to_string());
        let thread = std::thread::spawn(move || run(&wanted, &app_id, &pipe, timing));
        Self { send: Some(send), thread: Some(thread) }
    }

    /// `None` shows nothing.
    pub fn set(&self, activity: Option<Value>) {
        if let Some(send) = &self.send {
            let _ = send.send(activity);
        }
    }
}

impl Drop for Discord {
    fn drop(&mut self) {
        self.send = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(wanted: &Receiver<Option<Value>>, app_id: &str, pipe: &str, timing: Timing) {
    let mut activity: Option<Value> = None;
    let mut connection: Option<Connection> = None;
    let mut retry_at = Instant::now();
    let mut sent_at: Option<Instant> = None;
    let mut complained = false;
    loop {
        let idle = activity.is_none() && connection.is_none();
        let next = if idle {
            wanted.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            wanted.recv_timeout(timing.between.min(Duration::from_secs(1)))
        };
        match next {
            Ok(latest) => activity = wanted.try_iter().last().unwrap_or(latest),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if connection.is_none() && activity.is_some() && Instant::now() >= retry_at {
            let mut refused = false;
            connection = Connection::open(app_id, pipe, &mut refused);
            retry_at = Instant::now() + timing.retry;
            if refused && !complained {
                complained = true;
                log::line("Discord did not accept the application ID. Check it under Fastrap's Discord settings");
            }
        }
        let Some(open) = &mut connection else { continue };
        let changed = open.shown != activity;
        let due = sent_at.is_none_or(|at| at.elapsed() >= timing.between);
        let done = if changed && due {
            sent_at = Some(Instant::now());
            open.show(activity.clone())
        } else {
            open.listen()
        };
        if done.is_none() {
            connection = None;
        }
    }
    if let Some(open) = &mut connection
        && open.shown.is_some()
    {
        let _ = open.show(None);
    }
}

struct Connection {
    pipe: File,
    /// What Discord was last told.
    shown: Option<Value>,
    number: u64,
}

impl Connection {
    /// `None` when Discord is not there, which is normal and not worth a log line.
    fn open(app_id: &str, pipe: &str, refused: &mut bool) -> Option<Self> {
        let file = (0..10).find_map(|n| {
            OpenOptions::new()
                .read(true)
                .write(true)
                // Whoever serves the pipe may learn who we are, but not act as us.
                .security_qos_flags(SECURITY_IDENTIFICATION)
                .open(format!(r"\\.\pipe\{pipe}-{n}"))
                .ok()
        })?;
        let mut open = Connection { pipe: file, shown: None, number: 0 };
        open.write(HANDSHAKE, &json!({ "v": 1, "client_id": app_id }))?;
        let (operation, answer) = open.read(ANSWER_TIME)?;
        if operation != FRAME || answer["evt"] != "READY" {
            *refused = true;
            return None;
        }
        Some(open)
    }

    fn show(&mut self, activity: Option<Value>) -> Option<()> {
        self.number += 1;
        let message = json!({
            "cmd": "SET_ACTIVITY",
            "args": { "pid": std::process::id(), "activity": activity },
            "nonce": self.number.to_string(),
        });
        self.write(FRAME, &message)?;
        self.shown = activity;
        let (operation, answer) = self.read(ANSWER_TIME)?;
        if answer["evt"] == "ERROR" {
            log::line(format!("Discord refused the activity: {}", answer["data"]["message"].as_str().unwrap_or("no reason given")));
        }
        self.handle(operation, &answer)
    }

    /// Deals with whatever arrived unasked, and notices when Discord has closed.
    fn listen(&mut self) -> Option<()> {
        while self.waiting()? > 0 {
            let (operation, message) = self.read(ANSWER_TIME)?;
            self.handle(operation, &message)?;
        }
        Some(())
    }

    fn handle(&mut self, operation: u32, message: &Value) -> Option<()> {
        match operation {
            PING => self.write(PONG, message),
            CLOSE => None,
            _ => Some(()),
        }
    }

    fn write(&mut self, operation: u32, message: &Value) -> Option<()> {
        let body = message.to_string().into_bytes();
        let mut frame = Vec::with_capacity(body.len() + 8);
        frame.extend(operation.to_le_bytes());
        frame.extend((body.len() as u32).to_le_bytes());
        frame.extend(body);
        self.pipe.write_all(&frame).ok()
    }

    /// Bytes ready to be read, without waiting for any.
    fn waiting(&self) -> Option<u32> {
        let mut ready = 0;
        // SAFETY: the handle is our open pipe; only the count is asked for.
        let ok = unsafe {
            PeekNamedPipe(self.pipe.as_raw_handle(), std::ptr::null_mut(), 0, std::ptr::null_mut(), &mut ready, std::ptr::null_mut())
        };
        (ok != 0).then_some(ready)
    }

    fn fill(&mut self, buffer: &mut [u8], until: Instant) -> Option<()> {
        let mut filled = 0;
        while let Some(rest) = buffer.get_mut(filled..).filter(|r| !r.is_empty()) {
            let ready = self.waiting()? as usize;
            if ready == 0 {
                if Instant::now() >= until {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(10));
                continue;
            }
            let take = ready.min(rest.len());
            self.pipe.read_exact(rest.get_mut(..take)?).ok()?;
            filled += take;
        }
        Some(())
    }

    fn read(&mut self, limit: Duration) -> Option<(u32, Value)> {
        let until = Instant::now() + limit;
        let mut head = [[0u8; 4]; 2];
        self.fill(head.as_flattened_mut(), until)?;
        let [operation, length] = head.map(u32::from_le_bytes);
        if length > SIZE_LIMIT {
            return None;
        }
        let mut body = vec![0; length as usize];
        self.fill(&mut body, until)?;
        Some((operation, serde_json::from_slice(&body).unwrap_or(Value::Null)))
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::os::windows::io::FromRawHandle;
    use std::sync::atomic::{AtomicU32, Ordering};
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
    use windows_sys::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, PIPE_TYPE_BYTE, PIPE_WAIT};

    /// A stand-in for Discord on a pipe of its own name, so the real one is never spoken to.
    pub struct Fake {
        pub name: String,
        pub heard: Receiver<(u32, Value)>,
    }

    pub fn unused_name() -> String {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        format!("fastrap-test-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed))
    }

    /// Serves `name`-0, one client after another. A client is dropped after `each` messages.
    pub fn serve(name: String, each: usize) -> Fake {
        let (send, heard) = channel();
        let path: Vec<u16> = format!(r"\\.\pipe\{name}-0").encode_utf16().chain([0]).collect();
        let create = move || {
            // SAFETY: a NUL terminated name; the handle goes straight into a File that closes it.
            unsafe {
                let pipe = CreateNamedPipeW(path.as_ptr(), PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE | PIPE_WAIT, 4, 65536, 65536, 0, std::ptr::null());
                assert_ne!(pipe, INVALID_HANDLE_VALUE);
                File::from_raw_handle(pipe)
            }
        };
        let first = create();
        std::thread::spawn(move || {
            let mut next = Some(first);
            loop {
                let mut pipe = next.take().unwrap_or_else(&create);
                // SAFETY: waits for a client on our own pipe.
                unsafe { ConnectNamedPipe(pipe.as_raw_handle(), std::ptr::null_mut()) };
                for _ in 0..each {
                    let mut head = [0u8; 8];
                    if pipe.read_exact(&mut head).is_err() {
                        break;
                    }
                    let operation = u32::from_le_bytes(head[..4].try_into().unwrap());
                    let mut body = vec![0; u32::from_le_bytes(head[4..].try_into().unwrap()) as usize];
                    pipe.read_exact(&mut body).unwrap();
                    let message: Value = serde_json::from_slice(&body).unwrap();
                    let answer = json!({"cmd": "DISPATCH", "evt": if operation == HANDSHAKE { "READY" } else { "" }, "nonce": message["nonce"]}).to_string();
                    let mut frame = 1u32.to_le_bytes().to_vec();
                    frame.extend((answer.len() as u32).to_le_bytes());
                    frame.extend(answer.as_bytes());
                    if send.send((operation, message)).is_err() || pipe.write_all(&frame).is_err() {
                        break;
                    }
                }
                // Let the client take the last answer before the pipe goes.
                std::thread::sleep(Duration::from_millis(100));
            }
        });
        Fake { name, heard }
    }

    impl Fake {
        pub fn next(&self) -> (u32, Value) {
            self.heard.recv_timeout(Duration::from_secs(10)).expect("Discord heard nothing")
        }
    }

    fn timing(between: u64) -> Timing {
        Timing { between: Duration::from_millis(between), retry: Duration::from_millis(50) }
    }

    fn said(details: &str) -> Option<Value> {
        Some(json!({ "details": details }))
    }

    #[test]
    fn handshake_then_the_latest_state_wins_and_is_cleared_at_the_end() {
        let fake = serve(unused_name(), 100);
        let discord = Discord::new("123", &fake.name, timing(600));
        discord.set(said("one"));
        assert_eq!(fake.next(), (HANDSHAKE, json!({"v": 1, "client_id": "123"})));
        let (operation, first) = fake.next();
        assert_eq!((operation, first["cmd"].as_str()), (FRAME, Some("SET_ACTIVITY")));
        assert_eq!(first["args"]["pid"], std::process::id());
        assert_eq!(first["args"]["activity"]["details"], "one");

        let started = Instant::now();
        discord.set(said("two"));
        discord.set(said("three"));
        assert_eq!(fake.next().1["args"]["activity"]["details"], "three");
        assert!(started.elapsed() >= Duration::from_millis(400), "updates are spaced out");
        drop(discord);
        assert_eq!(fake.next().1["args"]["activity"], Value::Null);
        assert!(fake.heard.try_recv().is_err());
    }

    /// Shows a game on the real profile of whoever is signed in to Discord here, then takes it down.
    #[test]
    #[ignore = "shows a status on your own Discord profile for 8 seconds"]
    fn the_real_discord_shows_fastraps_application() {
        use crate::companion::{presence, web::{Online, Source}};
        use fastrap_core::{activity::Server, config::Config};
        let dir = tempfile::tempdir().unwrap();
        let game = Online(fastrap_core::paths::Paths::at(dir.path())).game(0, 17625359962, true);
        assert!(!game.name.is_empty() && game.icon.is_some(), "{game:?}");
        let since = std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap().as_millis() as u64;
        let server = Server { place: 17625359962, job: "00000000-0000-0000-0000-000000000000".into(), ..Default::default() };
        let playing = presence::Playing { server, name: game.name, icon: game.icon, since, ..Default::default() };
        let config = Config { discord_join_button: true, ..Default::default() };
        let activity = presence::activity(&config, &playing, &Default::default());

        let mut refused = false;
        let mut open = Connection::open(config.discord_app(), PIPE, &mut refused).expect("no answer from Discord");
        for shown in [activity, Value::Null] {
            open.write(FRAME, &json!({ "cmd": "SET_ACTIVITY", "args": { "pid": std::process::id(), "activity": shown }, "nonce": "1" })).unwrap();
            let (_, answer) = open.read(ANSWER_TIME).unwrap();
            println!("{:#}", answer);
            assert_ne!(answer["evt"], "ERROR");
            if !shown.is_null() {
                assert_eq!(answer["data"]["name"], "Fastrap");
                std::thread::sleep(Duration::from_secs(8));
            }
        }
    }

    #[test]
    fn discord_starting_late_or_restarting_is_picked_up() {
        let name = unused_name();
        let discord = Discord::new("123", &name, timing(10));
        discord.set(said("waiting"));
        std::thread::sleep(Duration::from_millis(150));
        // Each client is dropped after the handshake and one update.
        let fake = serve(name, 2);
        assert_eq!(fake.next().0, HANDSHAKE);
        assert_eq!(fake.next().1["args"]["activity"]["details"], "waiting");
        assert_eq!(fake.next().0, HANDSHAKE, "reconnected");
        assert_eq!(fake.next().1["args"]["activity"]["details"], "waiting");
    }

    #[test]
    fn nothing_to_show_means_no_connection() {
        let fake = serve(unused_name(), 10);
        let discord = Discord::new("123", &fake.name, timing(10));
        discord.set(None);
        std::thread::sleep(Duration::from_millis(100));
        drop(discord);
        assert!(fake.heard.try_recv().is_err());
    }
}
