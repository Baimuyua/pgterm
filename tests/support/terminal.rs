//! Exercise the compiled binary through a real PTY. Only a cursor position
//! reply is synthesized. All editing, history and SQL run through the CLI.
use nix::pty::{Winsize, openpty};
use std::{
    fs::File,
    io::{Read, Write},
    process::{Child, Command},
    thread,
    time::{Duration, Instant},
};

pub struct Terminal {
    process: Child,
    master: File,
}
impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}
impl Terminal {
    pub fn spawn(cmd: &mut Command, prompt: &str) -> Self {
        let dims = Winsize {
            ws_row: 35,
            ws_col: 160,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let pty = openpty(Some(&dims), None).unwrap();
        let master = File::from(pty.master);
        let slave = File::from(pty.slave);
        rustix::fs::fcntl_setfl(&master, rustix::fs::OFlags::NONBLOCK).unwrap();
        let process = cmd
            .stdin(slave.try_clone().unwrap())
            .stdout(slave.try_clone().unwrap())
            .stderr(slave)
            .spawn()
            .unwrap();
        let mut t = Self { master, process };
        t.expect("", prompt);
        t
    }

    pub fn expect(&mut self, input: &str, target: &str) -> String {
        self.master.write_all(input.as_bytes()).unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        let mut bytes = Vec::new();
        let mut count = 0;
        let mut buf = [0; 4096];
        while Instant::now() < end {
            match self.master.read(&mut buf) {
                Ok(0) => break,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if self.process.try_wait().unwrap().is_some() {
                        break;
                    }
                    thread::sleep(Duration::from_millis(10))
                }
                Err(e) => panic!("pty read failed {e}: {}", String::from_utf8_lossy(&bytes)),
                Ok(n) => {
                    bytes.extend_from_slice(&buf[..n]);
                    let raw = String::from_utf8_lossy(&bytes);
                    let requests = raw.matches("\x1b[6n").count() + raw.matches("\x1b[?6n").count();
                    while count < requests {
                        self.master.write_all(b"\x1b[1;1R").unwrap();
                        count += 1;
                    }
                    if raw.contains(target) {
                        return raw.into_owned();
                    }
                }
            }
        }
        panic!(
            "expected {target:?}, received {:?}",
            String::from_utf8_lossy(&bytes)
        )
    }
}
