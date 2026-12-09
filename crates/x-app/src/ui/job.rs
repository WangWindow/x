//! Background archive jobs, progress aggregation and password requests.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpui::Waker;
use x_archive::{
    ArchiveError, ArchiveResult, CancellationToken, OperationKind, OperationReport, Password,
    PasswordProvider, PasswordReason, PasswordRequest, ProgressEvent, ProgressReporter,
};

use super::archive::{LoadedArchive, ProgressSink};

/// The outcome of one background job.
pub enum JobOutput {
    /// A freshly listed archive.
    Archive(LoadedArchive),
    /// An operation summary.
    Report(OperationReport),
}

/// A password request waiting for a dialog response.
pub struct PasswordPrompt {
    /// Why the provider asked for a password.
    pub request: PasswordRequest,
    /// Sends the password back to the worker, or `None` to decline.
    pub response: Sender<Option<Password>>,
}

/// Events delivered by a running job.
pub enum JobEvent {
    /// The worker is blocked on a password dialog.
    Prompt(PasswordPrompt),
    /// The worker finished.
    Finished(Result<JobOutput, String>),
}

/// One running operation and its progress.
pub struct RunningJob {
    /// Operation being performed.
    pub kind: OperationKind,
    /// Bytes processed so far.
    pub processed: u64,
    /// Total bytes when known.
    pub total: Option<u64>,
    /// Entry currently being processed.
    pub current: Option<String>,
    /// When the job started.
    pub started: Instant,
    /// Cancellation token shared with the worker.
    pub cancellation: CancellationToken,
    /// Whether the user already asked to stop.
    pub cancelling: bool,
    /// Folder to open after a successful extraction.
    pub open_after: Option<std::path::PathBuf>,
    /// Archive to delete after a successful extraction.
    pub delete_source: Option<std::path::PathBuf>,
    prompts: Receiver<PasswordPrompt>,
    progress: Receiver<ProgressEvent>,
    result: Option<Receiver<Result<JobOutput, String>>>,
    warnings: Vec<String>,
}

impl RunningJob {
    /// Starts `job` on a worker thread and returns its handle.
    pub fn start<F>(kind: OperationKind, waker: Waker, job: F) -> Self
    where
        F: FnOnce(
                ProgressSink,
                CancellationToken,
                Arc<dyn PasswordProvider>,
            ) -> Result<JobOutput, String>
            + Send
            + 'static,
    {
        let cancellation = CancellationToken::new();
        let worker_cancellation = cancellation.clone();
        let (broker, prompts) = PasswordBroker::channel(cancellation.clone(), waker.clone());
        let password: Arc<dyn PasswordProvider> = broker;
        let (progress_sender, progress_events) = mpsc::channel();
        let progress: ProgressSink = Arc::new(WakingProgress {
            sender: progress_sender,
            waker: waker.clone(),
            last: Mutex::new(Instant::now() - Duration::from_secs(1)),
        });
        let (result_sender, result) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = result_sender.send(job(progress, worker_cancellation, password));
            waker.wake();
        });
        Self {
            kind,
            processed: 0,
            total: None,
            current: None,
            started: Instant::now(),
            cancellation,
            cancelling: false,
            open_after: None,
            delete_source: None,
            prompts,
            progress: progress_events,
            result: Some(result),
            warnings: Vec::new(),
        }
    }

    /// Drains progress and returns the next prompt or the final result.
    pub fn poll(&mut self) -> Option<JobEvent> {
        loop {
            match self.progress.try_recv() {
                Ok(event) => self.apply(event),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => break,
            }
        }
        match self.prompts.try_recv() {
            Ok(prompt) => return Some(JobEvent::Prompt(prompt)),
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {}
        }
        let result = self.result.as_ref()?;
        match result.try_recv() {
            Ok(result) => {
                while let Ok(event) = self.progress.try_recv() {
                    self.apply(event);
                }
                self.result = None;
                Some(JobEvent::Finished(result))
            }
            Err(TryRecvError::Disconnected) => {
                self.result = None;
                Some(JobEvent::Finished(Err(
                    "the archive worker stopped unexpectedly".to_owned(),
                )))
            }
            Err(TryRecvError::Empty) => None,
        }
    }

    /// Requests cancellation.
    pub fn cancel(&mut self) {
        self.cancelling = true;
        self.cancellation.cancel();
    }

    /// Returns the completion fraction from 0 to 1 when a total is known.
    #[must_use]
    pub fn fraction(&self) -> Option<f64> {
        self.total
            .filter(|total| *total > 0)
            .map(|total| (self.processed.min(total) as f64 / total as f64).clamp(0.0, 1.0))
    }

    /// Returns the processed bytes per second.
    #[must_use]
    pub fn speed(&self) -> f64 {
        let seconds = self.started.elapsed().as_secs_f64();
        if seconds <= 0.0 {
            0.0
        } else {
            self.processed as f64 / seconds
        }
    }

    /// Returns the estimated remaining seconds when a total is known.
    #[must_use]
    pub fn remaining(&self) -> Option<u64> {
        let total = self.total?;
        let speed = self.speed();
        if speed <= 0.0 || total <= self.processed {
            return Some(0);
        }
        Some(((total - self.processed) as f64 / speed).ceil() as u64)
    }

    /// Returns the most recent non-fatal warning.
    #[must_use]
    pub fn warning(&self) -> Option<&str> {
        self.warnings.last().map(String::as_str)
    }

    fn apply(&mut self, event: ProgressEvent) {
        match event {
            ProgressEvent::Started {
                operation,
                total_bytes,
            } => {
                self.kind = operation;
                self.processed = 0;
                self.total = total_bytes;
            }
            ProgressEvent::EntryStarted { name, .. } => {
                self.current = Some(name.to_string());
            }
            ProgressEvent::Bytes {
                processed, total, ..
            } => {
                self.processed = processed;
                self.total = total.or(self.total);
            }
            ProgressEvent::Warning(message) => {
                if self.warnings.len() >= 16 {
                    self.warnings.remove(0);
                }
                self.warnings.push(message);
            }
            ProgressEvent::Finished(report) => {
                self.processed = report.bytes_read.max(report.bytes_written);
            }
        }
    }
}

/// A progress reporter that sends events and wakes the UI, at most 20 times a second.
struct WakingProgress {
    sender: Sender<ProgressEvent>,
    waker: Waker,
    last: Mutex<Instant>,
}

impl ProgressReporter for WakingProgress {
    fn report(&self, event: ProgressEvent) {
        let important = !matches!(event, ProgressEvent::Bytes { .. });
        let _ = self.sender.send(event);
        if important {
            self.waker.wake();
            return;
        }
        let mut last = self
            .last
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if last.elapsed() >= Duration::from_millis(50) {
            *last = Instant::now();
            drop(last);
            self.waker.wake();
        }
    }
}

/// Bridges synchronous native password callbacks to the asynchronous UI.
pub struct PasswordBroker {
    prompts: Sender<PasswordPrompt>,
    cancellation: CancellationToken,
    cached: Mutex<Option<Password>>,
    waker: Waker,
}

impl PasswordBroker {
    /// Creates a provider and the receiver consumed by the workspace.
    pub fn channel(
        cancellation: CancellationToken,
        waker: Waker,
    ) -> (Arc<Self>, Receiver<PasswordPrompt>) {
        let (prompts, receiver) = mpsc::channel();
        (
            Arc::new(Self {
                prompts,
                cancellation,
                cached: Mutex::new(None),
                waker,
            }),
            receiver,
        )
    }
}

impl PasswordProvider for PasswordBroker {
    fn request(&self, request: PasswordRequest) -> ArchiveResult<Option<Password>> {
        if self.cancellation.is_cancelled() {
            return Err(ArchiveError::Cancelled);
        }
        let mut cached = self
            .cached
            .lock()
            .map_err(|_| ArchiveError::backend("password prompt", "password cache is poisoned"))?;
        if request.reason == PasswordReason::Retry {
            *cached = None;
        } else if let Some(password) = cached.clone() {
            return Ok(Some(password));
        }
        drop(cached);
        let (response, receiver) = mpsc::channel();
        self.prompts
            .send(PasswordPrompt { request, response })
            .map_err(|_| {
                ArchiveError::backend("password prompt", "the UI is no longer available")
            })?;
        self.waker.wake();

        loop {
            if self.cancellation.is_cancelled() {
                return Err(ArchiveError::Cancelled);
            }
            match receiver.recv_timeout(Duration::from_millis(50)) {
                Ok(password) => {
                    if let Some(value) = password.clone() {
                        let mut cached = self.cached.lock().map_err(|_| {
                            ArchiveError::backend("password prompt", "password cache is poisoned")
                        })?;
                        *cached = Some(value);
                    }
                    return Ok(password);
                }
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(ArchiveError::backend(
                        "password prompt",
                        "the password dialog was closed",
                    ));
                }
            }
        }
    }
}

/// A pending password dialog owned by the UI.
pub struct PendingPassword {
    /// The response channel.
    pub response: Sender<Option<Password>>,
    /// Current field contents.
    pub input: String,
    /// Whether the provider rejected an earlier password.
    pub retry: bool,
    answered: AtomicBool,
}

impl PendingPassword {
    /// Creates a pending prompt from a worker request.
    #[must_use]
    pub fn new(prompt: PasswordPrompt) -> Self {
        Self {
            retry: prompt.request.reason == PasswordReason::Retry,
            response: prompt.response,
            input: String::new(),
            answered: AtomicBool::new(false),
        }
    }

    /// Sends the first answer and reports whether it was delivered.
    pub fn answer(&self, password: Option<Password>) -> bool {
        if self.answered.swap(true, Ordering::AcqRel) {
            return false;
        }
        self.response.send(password).is_ok()
    }
}
