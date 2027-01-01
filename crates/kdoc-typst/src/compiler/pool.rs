//! Dedicated native worker thread pool enforcing bounded concurrency,
//! queue backpressure, and wall-clock timeouts without subprocess `kill -9`.

use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use crate::TypstError;
use crate::generator::SourcePackage;

use super::fallback::compile_source_package;
use super::world::FontCollection;
use super::{CompileOptions, CompileResult};

struct CompileJob {
    pkg: SourcePackage,
    fonts: Arc<FontCollection>,
    opts: CompileOptions,
    reply: mpsc::SyncSender<Result<CompileResult, TypstError>>,
}

/// Fixed-size worker pool isolating embedded Typst compilations from server event loops.
pub struct TypstCompilePool {
    tx: Option<mpsc::SyncSender<CompileJob>>,
    workers: Vec<thread::JoinHandle<()>>,
}

impl TypstCompilePool {
    /// Creates a worker pool with `worker_count` OS threads and a bounded job queue.
    pub fn new(worker_count: usize, max_queued_jobs: usize) -> Result<Self, TypstError> {
        let count = worker_count.max(1);
        let queue_cap = max_queued_jobs.max(count);
        let (tx, rx) = mpsc::sync_channel::<CompileJob>(queue_cap);
        let shared_rx = Arc::new(Mutex::new(rx));
        let mut workers = Vec::with_capacity(count);

        for idx in 0..count {
            let rx_clone = Arc::clone(&shared_rx);
            let handle = thread::Builder::new()
                .name(format!("kdoc-typst-{idx}"))
                .spawn(move || {
                    loop {
                        let job = {
                            let Ok(guard) = rx_clone.lock() else {
                                break;
                            };
                            guard.recv()
                        };
                        let Ok(job) = job else {
                            break;
                        };
                        let res = compile_source_package(&job.pkg, job.fonts, &job.opts);
                        let _ = job.reply.send(res);
                    }
                })
                .map_err(|e| TypstError::CompileFailed(format!("spawn typst worker: {e}")))?;
            workers.push(handle);
        }

        Ok(Self {
            tx: Some(tx),
            workers,
        })
    }

    /// Submits a compilation job, returning `PoolBusy` if saturated or
    /// `CompileTimeout` if execution exceeds `opts.limits.timeout_ms`.
    pub fn compile(
        &self,
        pkg: SourcePackage,
        fonts: Arc<FontCollection>,
        opts: CompileOptions,
    ) -> Result<CompileResult, TypstError> {
        opts.limits.validate_package(&pkg)?;
        let tx = self
            .tx
            .as_ref()
            .ok_or_else(|| TypstError::CompileFailed("typst compile pool shut down".to_string()))?;
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        let timeout = Duration::from_millis(opts.limits.timeout_ms.max(1));
        tx.try_send(CompileJob {
            pkg,
            fonts,
            opts,
            reply: reply_tx,
        })
        .map_err(|err| match err {
            mpsc::TrySendError::Full(_) => TypstError::PoolBusy,
            mpsc::TrySendError::Disconnected(_) => {
                TypstError::CompileFailed("typst compile pool shut down".to_string())
            }
        })?;
        reply_rx.recv_timeout(timeout).map_err(|err| match err {
            mpsc::RecvTimeoutError::Timeout => TypstError::CompileTimeout,
            mpsc::RecvTimeoutError::Disconnected => {
                TypstError::CompileFailed("typst worker terminated unexpectedly".to_string())
            }
        })?
    }
}

impl Drop for TypstCompilePool {
    fn drop(&mut self) {
        self.tx.take();
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}
