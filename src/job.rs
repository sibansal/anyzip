//! Background jobs. A worker thread reports progress through shared state and
//! blocks on a channel when it needs an answer (password, overwrite).

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default)]
pub struct FileDesc {
    pub path: String,
    pub size: String,
    pub modified: String,
}

#[derive(Clone, Debug)]
pub enum Prompt {
    Password,
    Overwrite { existing: FileDesc, new: FileDesc },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverwriteAnswer {
    Yes,
    YesAll,
    No,
    NoAll,
    AutoRename,
    Cancel,
}

#[derive(Clone, Debug)]
pub enum Reply {
    Password(Option<String>),
    Overwrite(OverwriteAnswer),
}

#[derive(Debug, Default)]
pub struct State {
    pub status: String,
    pub current: String,
    pub percent: Option<u8>,
    pub total_bytes: u64,
    pub total_files: u64,
    pub files_done: u64,
    /// Bytes processed, when the operation knows it exactly.
    pub processed: Option<u64>,
    /// File whose size is shown as "Compressed size".
    pub output_file: Option<PathBuf>,
    pub errors: Vec<String>,
    pub paused: bool,
    pub cancelled: bool,
    pub done: bool,
    pub prompt: Option<Prompt>,
    pub paused_total: Duration,
    pub paused_since: Option<Instant>,
    /// Process id of the running engine, for pause/cancel.
    pub pid: Option<u32>,
    pub background: bool,
    /// Engine output so far, for operations that report while running.
    pub output: String,
}

#[derive(Debug, Default)]
pub struct Output {
    /// Raw text for listings, checksums and benchmark output.
    pub text: String,
    /// Password that was used, so it can be remembered for the open archive.
    pub password: Option<String>,
}

pub type Repaint = Arc<dyn Fn() + Send + Sync>;

pub struct Worker {
    pub state: Arc<Mutex<State>>,
    pub replies: Receiver<Reply>,
    pub repaint: Repaint,
    pub password: Option<String>,
}

impl Worker {
    pub fn lock(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    pub fn update(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.lock());
        (self.repaint)();
    }

    pub fn error(&self, msg: impl Into<String>) {
        let msg = msg.into();
        self.update(|s| s.errors.push(msg));
    }

    pub fn cancelled(&self) -> bool {
        self.lock().cancelled
    }

    /// Blocks while the job is paused. Returns an error once cancelled.
    pub fn checkpoint(&self) -> anyhow::Result<()> {
        loop {
            let (paused, cancelled) = {
                let s = self.lock();
                (s.paused, s.cancelled)
            };
            if cancelled {
                anyhow::bail!(CANCELLED);
            }
            if !paused {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    pub fn ask(&self, prompt: Prompt) -> Option<Reply> {
        self.update(|s| s.prompt = Some(prompt));
        let reply = self.replies.recv().ok();
        self.update(|s| s.prompt = None);
        reply
    }

    /// The known password, or one asked from the user.
    pub fn get_password(&mut self) -> Option<String> {
        if self.password.is_none()
            && let Some(Reply::Password(p)) = self.ask(Prompt::Password)
        {
            self.password = p;
        }
        self.password.clone()
    }
}

pub const CANCELLED: &str = "Cancelled";

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct Job {
    pub title: String,
    pub state: Arc<Mutex<State>>,
    pub started: Instant,
    replies: Sender<Reply>,
    result: Receiver<anyhow::Result<Output>>,
}

impl Job {
    pub fn spawn(
        title: impl Into<String>,
        repaint: Repaint,
        password: Option<String>,
        work: impl FnOnce(&mut Worker) -> anyhow::Result<Output> + Send + 'static,
    ) -> Job {
        let state = Arc::new(Mutex::new(State::default()));
        let (reply_tx, reply_rx) = channel();
        let (result_tx, result_rx) = channel();
        let mut worker = Worker {
            state: state.clone(),
            replies: reply_rx,
            repaint,
            password,
        };
        std::thread::spawn(move || {
            let mut result = work(&mut worker);
            if let Ok(out) = &mut result {
                out.password = worker.password.clone();
            }
            worker.lock().done = true;
            let _ = result_tx.send(result);
            (worker.repaint)();
        });
        Job {
            title: title.into(),
            state,
            started: Instant::now(),
            replies: reply_tx,
            result: result_rx,
        }
    }

    pub fn lock(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    pub fn try_result(&self) -> Option<anyhow::Result<Output>> {
        self.result.try_recv().ok()
    }

    /// Waits for the job, answering prompts with `answer`. Used by tests.
    pub fn wait(&self, mut answer: impl FnMut(&Prompt) -> Reply) -> anyhow::Result<Output> {
        loop {
            if let Some(r) = self.try_result() {
                return r;
            }
            let prompt = self.lock().prompt.take();
            if let Some(p) = prompt {
                self.reply(answer(&p));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub fn reply(&self, reply: Reply) {
        self.lock().prompt = None;
        let _ = self.replies.send(reply);
    }

    pub fn elapsed(&self) -> Duration {
        let s = self.lock();
        let paused = s.paused_total + s.paused_since.map(|t| t.elapsed()).unwrap_or_default();
        self.started.elapsed().saturating_sub(paused)
    }

    fn signal(pid: Option<u32>, sig: i32) {
        if let Some(pid) = pid {
            // SAFETY: plain signal to a child process this job started.
            unsafe { libc::kill(pid as i32, sig) };
        }
    }

    pub fn set_paused(&self, paused: bool) {
        let mut s = self.lock();
        if s.paused == paused {
            return;
        }
        s.paused = paused;
        if paused {
            s.paused_since = Some(Instant::now());
        } else if let Some(t) = s.paused_since.take() {
            s.paused_total += t.elapsed();
        }
        Self::signal(s.pid, if paused { libc::SIGSTOP } else { libc::SIGCONT });
    }

    /// Lowers or restores the engine's scheduling priority.
    pub fn set_background(&self, background: bool) {
        let mut s = self.lock();
        s.background = background;
        if let Some(pid) = s.pid {
            // Unprivileged processes cannot raise priority again, so this uses
            // the Darwin background band, which is reversible.
            const PRIO_DARWIN_PROCESS: i32 = 4;
            const PRIO_DARWIN_BG: i32 = 0x1000;
            // SAFETY: setpriority on a child process id.
            unsafe {
                libc::setpriority(
                    PRIO_DARWIN_PROCESS,
                    pid,
                    if background { PRIO_DARWIN_BG } else { 0 },
                );
            }
        }
    }

    pub fn cancel(&self) {
        let pid = {
            let mut s = self.lock();
            s.cancelled = true;
            s.paused = false;
            s.pid
        };
        Self::signal(pid, libc::SIGCONT);
        Self::signal(pid, libc::SIGTERM);
        // Unblock a worker that is waiting for an answer.
        let prompt = self.lock().prompt.take();
        match prompt {
            Some(Prompt::Password) => self.reply(Reply::Password(None)),
            Some(Prompt::Overwrite { .. }) => self.reply(Reply::Overwrite(OverwriteAnswer::Cancel)),
            None => {}
        }
    }
}
