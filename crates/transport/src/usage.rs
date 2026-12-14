//! Aggregate only. There is no per-request queue, client identity, URL, error
//! message, or request/response content in the on-disk schema.
use http::StatusCode;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::File,
    future::Future,
    io::{self, Read, Write},
    path::PathBuf,
    sync::Mutex,
    time::Duration,
};
use time::{Date, OffsetDateTime};

#[derive(Clone, Default, Deserialize, Serialize)]
struct Day {
    requests: u64,
    compression_route: u64,
    errors: u64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    error_codes: BTreeMap<u16, u64>,
}

#[derive(Default, Clone, Deserialize, Serialize)]
pub(crate) struct Report {
    days: BTreeMap<String, Day>,
}

impl Report {
    fn rotate(&mut self, today: Date) {
        let mut old = std::mem::take(&mut self.days);
        for age in 0..30 {
            let date = (today - time::Duration::days(age)).to_string();
            if let Some(mut day) = old.remove(&date) {
                day.error_codes
                    .retain(|code, _| age < 3 && (400..=599).contains(code));
                self.days.insert(date, day);
            }
        }
    }
}

struct Pending {
    report: Report,
    date: Date,
    dirty: bool,
}

impl Pending {
    fn rotate(&mut self) {
        let today = OffsetDateTime::now_utc().date();
        if today != self.date {
            self.date = today;
            self.report.rotate(today);
            self.dirty = true;
        }
    }
}

pub(crate) struct Usage {
    path: PathBuf,
    pending: Mutex<Pending>,
}

impl Usage {
    pub fn new(path: PathBuf) -> Self {
        let date = OffsetDateTime::now_utc().date();
        let loaded: Option<Report> = File::open(&path)
            .ok()
            .and_then(|f| serde_json::from_reader(f.take(128 * 1024)).ok());
        let dirty = loaded.is_some();
        let mut report = loaded.unwrap_or_default();
        report.rotate(date);
        Self {
            path,
            pending: Mutex::new(Pending {
                report,
                date,
                dirty,
            }),
        }
    }

    pub fn record(&self, status: StatusCode, compression_route: bool) {
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        pending.rotate();
        pending.dirty = true;
        let date = pending.date.to_string();
        let day = pending.report.days.entry(date).or_default();
        day.requests = day.requests.saturating_add(1);
        day.compression_route = day
            .compression_route
            .saturating_add(u64::from(compression_route));
        if status.is_client_error() || status.is_server_error() {
            day.errors = day.errors.saturating_add(1);
            let code = day.error_codes.entry(status.as_u16()).or_default();
            *code = code.saturating_add(1);
        }
    }

    pub fn snapshot(&self) -> Report {
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        pending.rotate();
        pending.report.clone()
    }

    async fn flush(&self) {
        let report = {
            let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            pending.rotate();
            if !pending.dirty {
                return;
            }
            pending.dirty = false;
            pending.report.clone()
        };
        let path = self.path.clone();
        let result = tokio::task::spawn_blocking(move || -> io::Result<()> {
            let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
            std::fs::create_dir_all(parent)?;
            let mut temp = tempfile::NamedTempFile::new_in(parent)?;
            serde_json::to_writer(&mut temp, &report)?;
            temp.flush()?;
            temp.as_file().sync_all()?;
            temp.persist(path)?;
            Ok(())
        })
        .await;
        if !matches!(result, Ok(Ok(()))) {
            self.pending.lock().unwrap_or_else(|e| e.into_inner()).dirty = true;
        }
    }

    /// A single writer batches updates. At most one file operation may be
    /// outstanding. A clean shutdown forces the last batch to disk.
    pub async fn serve(&self, server: impl Future<Output = io::Result<()>>) -> io::Result<()> {
        let mut tick = tokio::time::interval(Duration::from_secs(5));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        tokio::pin!(server);
        loop {
            tokio::select! {
                result=&mut server=>{self.flush().await;return result;},
                _=tick.tick()=> {
                    let write=self.flush();
                    tokio::pin!(write);
                    tokio::select! {
                        result=&mut server=>{write.await;self.flush().await;return result;},
                        _=&mut write=>{},
                    }
                },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn privacy_windows_are_utc_calendar_days() {
        let date = OffsetDateTime::now_utc().date();
        let mut report = Report::default();
        for age in -1..=32 {
            let mut day = Day::default();
            day.error_codes.insert(503, 5);
            report
                .days
                .insert((date - time::Duration::days(age)).to_string(), day);
        }
        report.rotate(date);
        assert_eq!(report.days.len(), 30);
        assert_eq!(
            report
                .days
                .values()
                .filter(|day| !day.error_codes.is_empty())
                .count(),
            3
        );
    }

    #[tokio::test]
    async fn clean_shutdown_flushes_the_batch_and_restart_preserves_counts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("usage.json");
        let stats = Usage::new(path.clone());
        stats.record(StatusCode::OK, true);
        stats.record(StatusCode::BAD_GATEWAY, false);
        stats.serve(async { Ok(()) }).await.unwrap();
        let loaded = Usage::new(path).snapshot();
        let day = loaded.days.values().next().unwrap();
        assert_eq!((day.requests, day.compression_route, day.errors), (2, 1, 1));
        assert_eq!(day.error_codes.get(&502), Some(&1));
    }
}
