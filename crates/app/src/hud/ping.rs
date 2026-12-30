//! The time to Roblox's data center and back.
//!
//! Game servers do not answer pings. The machines that answer for Roblox's network in the same
//! data center do, at `.4` and `.3` of the server's own address range, and they stand next to it.

use std::ffi::c_void;
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::NetworkManagement::IpHelper::{ICMP_ECHO_REPLY, IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho};

const EVERY: Duration = Duration::from_secs(2);
const PATIENCE: Duration = Duration::from_millis(1500);
/// How many pings the share of lost ones is taken from: a minute's worth.
const REMEMBERED: usize = 30;
const HTTPS: u16 = 443;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Reading {
    pub ms: Option<u32>,
    /// Share of the last minute's pings that did not come back, once there are enough.
    pub loss: Option<f32>,
}

/// How a data center can be reached.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Way {
    Echo(Ipv4Addr),
    /// Opening a connection takes one trip there and back too.
    Connect(Ipv4Addr),
}

struct Echo(HANDLE);

impl Echo {
    fn open() -> Option<Echo> {
        // SAFETY: no arguments; the result is checked.
        let handle = unsafe { IcmpCreateFile() };
        (handle != INVALID_HANDLE_VALUE).then_some(Echo(handle))
    }

    fn send(&self, to: Ipv4Addr) -> Option<u32> {
        let data = [0x46u8; 32];
        // Room for one reply, its data and an error message, aligned for the reply.
        let mut reply = [0u64; 32];
        // SAFETY: both buffers are valid for the sizes passed.
        let count = unsafe {
            IcmpSendEcho(
                self.0,
                u32::from_ne_bytes(to.octets()),
                data.as_ptr() as *const c_void,
                data.len() as u16,
                std::ptr::null(),
                reply.as_mut_ptr() as *mut c_void,
                size_of_val(&reply) as u32,
                PATIENCE.as_millis() as u32,
            )
        };
        // SAFETY: with a count above zero, Windows wrote a reply at the start of the buffer.
        let first = unsafe { &*(reply.as_ptr() as *const ICMP_ECHO_REPLY) };
        (count > 0 && first.Status == 0).then_some(first.RoundTripTime)
    }
}

impl Drop for Echo {
    fn drop(&mut self) {
        // SAFETY: the handle came from `IcmpCreateFile` and is closed once.
        unsafe { IcmpCloseHandle(self.0) };
    }
}

fn connect(to: Ipv4Addr) -> Option<u32> {
    let start = Instant::now();
    TcpStream::connect_timeout(&SocketAddr::from((to, HTTPS)), PATIENCE).ok()?;
    Some(start.elapsed().as_millis() as u32)
}

impl Way {
    fn go(self, echo: &Echo) -> Option<u32> {
        match self {
            Way::Echo(to) => echo.send(to),
            Way::Connect(to) => connect(to),
        }
    }
}

/// Whose answers say how far away this server is, best first.
fn ways(server: Ipv4Addr) -> Vec<Way> {
    let [a, b, c, _] = server.octets();
    // Only Roblox's own network has these neighbours.
    if (a, b) != (128, 116) {
        return vec![Way::Echo(server)];
    }
    let near = |last| Ipv4Addr::new(a, b, c, last);
    vec![Way::Echo(near(4)), Way::Echo(near(3)), Way::Connect(near(4)), Way::Connect(near(3)), Way::Echo(server)]
}

/// Pings on a thread of its own until it is dropped.
pub struct Ping {
    target: Sender<Option<Ipv4Addr>>,
    reading: Arc<Mutex<Reading>>,
}

impl Ping {
    pub fn new() -> Ping {
        let (target, targets) = channel::<Option<Ipv4Addr>>();
        let reading = Arc::new(Mutex::new(Reading::default()));
        let shared = reading.clone();
        // Not joined: it ends by itself when nobody asks any more.
        std::thread::spawn(move || {
            fastrap_core::system::yield_to_game();
            let put = |value| *shared.lock().unwrap_or_else(PoisonError::into_inner) = value;
            let mut server = None;
            let mut way = None;
            let mut last: Vec<bool> = Vec::new();
            let mut echo = None;
            loop {
                let next = if server.is_some() { targets.recv_timeout(EVERY) } else { targets.recv().map_err(|_| RecvTimeoutError::Disconnected) };
                match next {
                    Ok(to) => {
                        (server, way) = (to, None);
                        last.clear();
                        put(Reading::default());
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
                let Some(to) = server else { continue };
                if echo.is_none() {
                    echo = Echo::open();
                }
                let Some(echo) = &echo else { continue };
                let ms = match way {
                    Some(way) => Way::go(way, echo),
                    None => ways(to).into_iter().find_map(|w| w.go(echo).inspect(|_| way = Some(w))),
                };
                if way.is_none() {
                    continue;
                }
                last.push(ms.is_some());
                if last.len() > REMEMBERED {
                    last.remove(0);
                }
                // Several lost in a row: that machine may have stopped answering.
                if last.len() >= 4 && last.iter().rev().take(4).all(|ok| !ok) {
                    way = None;
                }
                let lost = last.iter().filter(|ok| !**ok).count();
                put(Reading { ms, loss: (last.len() >= 5).then(|| lost as f32 / last.len() as f32) });
            }
        });
        Ping { target, reading }
    }

    /// Follows another server, or none.
    pub fn aim(&self, server: Option<&str>) {
        let _ = self.target.send(server.and_then(|ip| ip.parse().ok()));
    }

    pub fn read(&self) -> Reading {
        *self.reading.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_robloxs_own_range_has_neighbours() {
        assert_eq!(ways(Ipv4Addr::new(128, 116, 14, 33))[0], Way::Echo(Ipv4Addr::new(128, 116, 14, 4)));
        assert_eq!(ways(Ipv4Addr::new(10, 1, 2, 3)), [Way::Echo(Ipv4Addr::new(10, 1, 2, 3))]);
    }

    #[test]
    fn this_pc_answers_itself() {
        let ping = Ping::new();
        ping.aim(Some("127.0.0.1"));
        let start = Instant::now();
        while ping.read().ms.is_none() {
            assert!(start.elapsed() < Duration::from_secs(5), "no answer");
            std::thread::sleep(Duration::from_millis(20));
        }
        ping.aim(None);
        let start = Instant::now();
        while ping.read() != Reading::default() {
            assert!(start.elapsed() < Duration::from_secs(5), "still remembers the old server");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
