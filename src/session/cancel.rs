//! Handle interruption without keeping a cancellation token for an idle session.
use super::Session;
use pgterm_connection::CancelToken;
use signal_hook::{
    consts::SIGINT,
    iterator::{Handle, Signals},
};
use std::{
    io,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
};

impl Session {
    pub(super) fn with_cancel<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        *self.cancel.token.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(self.conn.cancel_token());
        let outcome = f(self);
        *self.cancel.token.lock().unwrap_or_else(|e| e.into_inner()) = None;
        outcome
    }

    pub(super) fn cancel_message(&mut self) -> Result<(), String> {
        self.diagnostics
            .record(super::Level::Warning, format_args!("Query cancelled."));
        if self
            .config
            .boolean("destructive_warning_restarts_connection")
        {
            let conn = self.conn.reconnect()?;
            self.replace_connection(conn);
            eprintln!("cancelled query and restarted connection");
        } else {
            eprintln!("cancelled query");
        }
        Ok(())
    }
}

pub(super) struct CancelWorker {
    token: Arc<Mutex<Option<CancelToken>>>,
    interrupted: Arc<AtomicBool>,
    handle: Handle,
    thread: Option<JoinHandle<()>>,
}

impl CancelWorker {
    pub(super) fn new() -> io::Result<Self> {
        let mut signals = Signals::new([SIGINT])?;
        let handle = signals.handle();
        let token = Arc::new(Mutex::new(None::<CancelToken>));
        let interrupted = Arc::new(AtomicBool::new(false));
        let active = token.clone();
        let flag = interrupted.clone();
        let thread = thread::spawn(move || {
            for _ in signals.forever() {
                flag.store(true, Ordering::Relaxed);
                let token = active.lock().unwrap_or_else(|e| e.into_inner()).clone();
                if let Some(token) = token {
                    let _ = token.cancel();
                }
            }
        });
        Ok(Self {
            token,
            interrupted,
            handle,
            thread: Some(thread),
        })
    }
    pub(super) fn interrupted(&self) -> bool {
        self.interrupted.load(Ordering::Relaxed)
    }
    pub(super) fn clear(&self) {
        self.interrupted.store(false, Ordering::Relaxed);
    }
}
impl Drop for CancelWorker {
    fn drop(&mut self) {
        self.handle.close();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
