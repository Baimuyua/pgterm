//! At most one catalog reader and one replaceable pending request. A catalog
//! built for an earlier database can never become visible after a switch.
use super::{Catalog, Completer, Session};
use std::{
    sync::{Arc, Mutex},
    thread,
};

type Job = Box<dyn FnOnce() -> Option<Catalog> + Send>;
#[derive(Default)]
struct State {
    worker: bool,
    revision: u64,
    pending: Option<Job>,
}

#[derive(Default)]
pub(super) struct Refresh(Arc<Mutex<State>>);
impl Refresh {
    pub(super) fn running(&self) -> bool {
        self.0.lock().unwrap().worker
    }
    pub(super) fn invalidate(&self) {
        let mut state = self.0.lock().unwrap();
        state.pending = None;
        state.revision += 1;
    }
    fn request(&self, complete: Completer, load: Job) {
        let mut state = self.0.lock().unwrap();
        state.revision += 1;
        state.pending = Some(load);
        if state.worker {
            return;
        }
        state.worker = true;
        let shared = self.0.clone();
        thread::spawn(move || {
            loop {
                let (job, revision) = {
                    let mut state = shared.lock().unwrap();
                    let Some(job) = state.pending.take() else {
                        state.worker = false;
                        return;
                    };
                    (job, state.revision)
                };
                let result = job();
                let state = shared.lock().unwrap();
                if state.revision == revision
                    && let Some(catalog) = result
                {
                    complete.replace_catalog(catalog);
                }
            }
        });
    }
}

impl Session {
    pub(super) fn update_identity(&mut self) {
        if !self.virtual_database()
            && let Ok(row) = self.conn.client.query_one(
                "SELECT pg_backend_pid(), current_setting('is_superuser')",
                &[],
            )
        {
            self.info.pid = row.try_get(0).ok();
            self.info.superuser = row.try_get::<_, &str>(1).ok() == Some("on");
        }
    }
    pub(super) fn refresh_catalog(&mut self) {
        if self.virtual_database() {
            return;
        }
        if self.single_connection {
            if let Ok(catalog) = Catalog::load(&mut self.conn.client) {
                self.complete.replace_catalog(catalog);
            }
            return;
        }
        let live_search_path = Catalog::current_search_path(&mut self.conn.client).ok();
        let open = self.conn.opener(&self.conn.database);
        self.refresh.request(
            self.complete.clone(),
            Box::new(move || {
                let mut connection = open().ok()?;
                let mut catalog = Catalog::load(&mut connection.client).ok()?;
                if let Some(path) = live_search_path {
                    catalog.search_path = path;
                }
                Some(catalog)
            }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::mpsc,
        time::{Duration, Instant},
    };

    fn database(name: &str) -> Catalog {
        Catalog {
            databases: vec![name.to_owned()],
            ..Catalog::default()
        }
    }

    #[test]
    fn switching_drops_stale_results_and_coalesces_pending_requests() {
        let refresh = Refresh::default();
        let complete = Completer::default();
        let (started, ready) = mpsc::channel();
        let (resume, paused) = mpsc::channel();
        let timeout = Duration::from_secs(5);
        refresh.request(
            complete.clone(),
            Box::new(move || {
                started.send(()).unwrap();
                paused.recv_timeout(timeout).unwrap();
                Some(database("stale"))
            }),
        );
        ready.recv_timeout(timeout).unwrap();
        refresh.invalidate();
        refresh.request(
            complete.clone(),
            Box::new(|| panic!("superseded request ran")),
        );
        let reader = complete.clone();
        refresh.request(
            complete.clone(),
            Box::new(move || {
                assert!(reader.complete(r"\c sta", 6, true).is_empty());
                Some(database("latest"))
            }),
        );
        resume.send(()).unwrap();
        let deadline = Instant::now() + timeout;
        while refresh.running() {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(2));
        }
        let values = complete.complete(r"\c lat", 6, true);
        assert!(values.iter().any(|c| c.value.trim() == "latest"));
    }
}
