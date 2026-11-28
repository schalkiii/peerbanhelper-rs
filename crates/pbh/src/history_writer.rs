//! 封禁历史异步写入：有界单 worker 队列，避免 SQLite 写锁阻塞 ban wave。

use pbh_db::{Database, HistoryRecord};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use tracing::warn;

enum HistoryWrite {
    Record(Box<HistoryRecord>),
    Flush(Arc<AtomicBool>),
}

/// 对齐上游 `PersistMetrics.asyncWriteIOExecutor`：封禁历史排队写入，不阻塞 ban wave。
/// 有界队列避免 SQLite 故障时内存无限增长；丢弃/失败计数让数据丢失可观测。
pub(crate) struct HistoryWriter {
    sender: mpsc::SyncSender<HistoryWrite>,
    dropped: AtomicU64,
    failed: Arc<AtomicU64>,
}

impl HistoryWriter {
    pub(crate) fn new(db: Arc<Database>) -> Self {
        Self::with_sink(4096, move |record| {
            db.insert_history(&record)
                .map(|_| ())
                .map_err(|error| error.to_string())
        })
    }

    fn with_sink<F>(capacity: usize, mut sink: F) -> Self
    where
        F: FnMut(HistoryRecord) -> Result<(), String> + Send + 'static,
    {
        let (sender, receiver) = mpsc::sync_channel::<HistoryWrite>(capacity.max(1));
        let failed = Arc::new(AtomicU64::new(0));
        let worker_failed = failed.clone();
        std::thread::Builder::new()
            .name("pbh-history-writer".to_string())
            .spawn(move || {
                while let Ok(message) = receiver.recv() {
                    match message {
                        HistoryWrite::Record(record) => {
                            if let Err(error) = sink(*record) {
                                worker_failed.fetch_add(1, Ordering::Relaxed);
                                warn!("insert history failed: {error}");
                            }
                        }
                        HistoryWrite::Flush(done) => {
                            done.store(true, Ordering::Release);
                        }
                    }
                }
            })
            .expect("spawn history writer");
        Self {
            sender,
            dropped: AtomicU64::new(0),
            failed,
        }
    }

    pub(crate) fn submit(&self, record: HistoryRecord) {
        if let Err(error) = self.sender.try_send(HistoryWrite::Record(Box::new(record))) {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            warn!("history queue is full or closed; record dropped: {error}");
        }
    }

    pub(crate) fn flush(&self) -> Result<(), String> {
        let failed_before = self.failed.load(Ordering::Relaxed);
        let done = Arc::new(AtomicBool::new(false));
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            match self.sender.try_send(HistoryWrite::Flush(done.clone())) {
                Ok(()) => break,
                Err(mpsc::TrySendError::Full(_)) => {
                    if Instant::now() >= deadline {
                        return Err(
                            "history queue did not accept flush request within 30s".to_string()
                        );
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    return Err("history writer is closed".to_string());
                }
            }
        }
        while !done.load(Ordering::Acquire) {
            if Instant::now() >= deadline {
                return Err("history flush did not complete within 30s".to_string());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let failed = self.failed.load(Ordering::Relaxed);
        if failed > failed_before {
            return Err(format!(
                "{} history writes failed during flush",
                failed - failed_before
            ));
        }
        Ok(())
    }

    pub(crate) fn dropped_count(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    #[cfg(test)]
    pub(crate) fn failed_count(&self) -> u64 {
        self.failed.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pbh_core::model::TorrentData;

    fn history_record(ip: &str) -> HistoryRecord {
        HistoryRecord {
            ban_at_ms: 1_700_000_000_000,
            unban_at_ms: 0,
            ip: ip.to_string(),
            port: 6881,
            peer_id: None,
            peer_client_name: None,
            peer_uploaded: None,
            peer_downloaded: None,
            peer_progress: 0.0,
            downloader_progress: 0.0,
            torrent: TorrentData {
                hash: "hash-a".to_string(),
                name: "示例种子".to_string(),
                progress: 0.0,
                total_size: 1,
                piece_size: 0,
                pieces_have: 0,
                completed_override: None,
                dlspeed: 0,
                upspeed: 0,
                is_private: Some(false),
            },
            module_name: "test".to_string(),
            rule_name: "test".to_string(),
            description: "test".to_string(),
            flags: None,
            downloader: "dl".to_string(),
            structured_data: None,
            peer_geoip: None,
        }
    }

    #[test]
    fn history_writer_bounds_queue_and_counts_drops() {
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let writer = HistoryWriter::with_sink(1, move |_| {
            let _ = started_tx.send(());
            let _ = release_rx.recv();
            Ok(())
        });

        writer.submit(history_record("1.1.1.1"));
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        writer.submit(history_record("1.1.1.2"));
        writer.submit(history_record("1.1.1.3"));
        assert!(writer.dropped_count() >= 1, "队列满时必须计数丢弃");

        release_tx.send(()).unwrap();
        release_tx.send(()).unwrap();
        writer.flush().unwrap();
    }

    #[test]
    fn history_writer_reports_sink_failures() {
        let writer = HistoryWriter::with_sink(4, |_| Err("disk full".to_string()));
        writer.submit(history_record("1.1.1.1"));
        let error = writer.flush().unwrap_err();
        assert!(error.contains("history writes failed"), "{error}");
        assert_eq!(writer.failed_count(), 1);
    }
}
