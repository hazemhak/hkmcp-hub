//! What all threads of the agent know: the rules, the running work, and whether something has to stop.
use crate::{config::Config, input, sys, win};
use arc_swap::ArcSwap;
use hkcua_protocol::{Mood, Permissions, Policy, Request, Status, ToHub};
use std::{
    collections::VecDeque,
    sync::{
        Arc, Condvar, LazyLock, Mutex,
        atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::SeqCst},
        mpsc,
    },
    time::{Duration, Instant},
};

/// Why something could not be done: a code for programs, and a text for people and models.
#[derive(Debug, Clone)]
pub struct Fail {
    pub code: &'static str,
    pub message: String,
}
pub type Res<T = ()> = Result<T, Fail>;
pub fn fail<T>(code: &'static str, message: impl Into<String>) -> Res<T> {
    Err(Fail { code, message: message.into() })
}
impl From<windows::core::Error> for Fail {
    fn from(e: windows::core::Error) -> Self {
        Self { code: "failed", message: format!("Windows said: {} ({:#x})", e.message().trim(), e.code().0) }
    }
}

/// Microseconds since the program started.
pub fn now_us() -> u64 {
    static ZERO: LazyLock<Instant> = LazyLock::new(Instant::now);
    ZERO.elapsed().as_micros() as u64 + 1
}

/// One request that runs or waits to run.
pub struct Job {
    pub id: String,
    pub request: Request,
    pub who: String,
    pub until: Instant,
    /// 0, or why it has to end.
    over: AtomicU8,
    /// Set for work from the chat on this computer: the answer goes there and not to the hub.
    pub chat: Option<mpsc::Sender<ToHub>>,
}
const CANCELLED: u8 = 1;
const STOPPED: u8 = 2;
const LOST: u8 = 3;
impl Job {
    pub fn new(id: String, request: Request, who: String, limit: Duration) -> Self {
        Self { id, request, who, until: Instant::now() + limit, over: AtomicU8::new(0), chat: None }
    }
}

thread_local! {
    /// This thread works for the chat on this computer now.
    static CHAT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
/// Says for whom this thread works from now on.
pub fn for_chat(on: bool) {
    CHAT.set(on);
}

pub struct Shared {
    pub config: ArcSwap<Config>,
    pub policy: ArcSwap<Policy>,
    pub name: ArcSwap<String>,
    pub stopped: AtomicBool,
    pub paused: AtomicBool,
    pub manual: AtomicBool,
    pub watched: AtomicBool,
    pub online: AtomicBool,
    /// When a person last used mouse or keyboard.
    pub person_at: AtomicU64,
    waiting: AtomicBool,
    /// Changes whenever something happens that somebody may wait for: a window, the focus, a stop.
    beat: Mutex<u64>,
    bell: Condvar,
    /// When something last changed on the screen.
    pub changed_at: AtomicU64,
    /// The running request and those that wait for it.
    open: Mutex<Vec<Arc<Job>>>,
    /// Requests that were already taken, also over earlier connections.
    seen: Mutex<VecDeque<String>>,
    pub jobs: Mutex<Option<mpsc::Sender<Arc<Job>>>>,
    pub out: Mutex<Option<tokio::sync::mpsc::UnboundedSender<ToHub>>>,
    /// Shown in the window and at the tray icon.
    pub news: ArcSwap<String>,
}

pub static SHARED: LazyLock<Shared> = LazyLock::new(|| Shared {
    config: ArcSwap::default(),
    policy: ArcSwap::default(),
    name: ArcSwap::default(),
    stopped: AtomicBool::new(false),
    paused: AtomicBool::new(false),
    manual: AtomicBool::new(false),
    watched: AtomicBool::new(false),
    online: AtomicBool::new(false),
    person_at: AtomicU64::new(0),
    waiting: AtomicBool::new(false),
    beat: Mutex::new(0),
    bell: Condvar::new(),
    changed_at: AtomicU64::new(0),
    open: Mutex::new(vec![]),
    seen: Mutex::default(),
    jobs: Mutex::new(None),
    out: Mutex::new(None),
    news: ArcSwap::default(),
});

impl Shared {
    /// Wakes everybody who waits for a change.
    pub fn ring(&self) {
        *self.beat.lock().unwrap() += 1;
        self.bell.notify_all();
    }
    pub fn beat(&self) -> u64 {
        *self.beat.lock().unwrap()
    }
    /// Sleeps until something happens after `seen`, or the time is over.
    pub fn listen(&self, seen: u64, limit: Duration) {
        let b = self.beat.lock().unwrap();
        let _ = self.bell.wait_timeout_while(b, limit, |b| *b == seen);
    }

    pub fn tell(&self, m: ToHub) {
        if let Some(o) = &*self.out.lock().unwrap() {
            let _ = o.send(m);
        }
    }
    pub fn note(&self, kind: &str, text: impl Into<String>) {
        self.tell(ToHub::Note { kind: kind.into(), text: text.into() });
    }

    /// The rules for what this thread does. The hub's rules are for the apps that come over the hub. The chat belongs to
    /// the person at the computer, so only what that person allows counts, and shells stay out of reach.
    pub fn rules(&self) -> Arc<Policy> {
        static OWN: LazyLock<Arc<Policy>> = LazyLock::new(|| Arc::new(Policy { user_quiet_ms: 1000, ..Policy::default() }));
        if CHAT.get() { OWN.clone() } else { self.policy.load_full() }
    }
    /// What both the hub and this computer allow.
    pub fn permissions(&self) -> Permissions {
        self.rules().permissions.and(self.config.load().permissions)
    }

    pub fn mood(&self) -> Mood {
        if self.stopped.load(SeqCst) {
            Mood::Stopped
        } else if sys::locked() {
            Mood::Locked
        } else if self.manual.load(SeqCst) {
            Mood::Manual
        } else if self.paused.load(SeqCst) {
            Mood::Paused
        } else if self.waiting.load(SeqCst) {
            Mood::Waiting
        } else if !self.open.lock().unwrap().is_empty() {
            Mood::Working
        } else {
            Mood::Ready
        }
    }
    pub fn status(&self) -> Status {
        let (app, title) = win::front().map(|w| (win::program(w), win::title(w))).unwrap_or_default();
        let s = sys::stats();
        let task = self.open.lock().unwrap().first().map(|j| j.who.clone());
        Status {
            mood: self.mood(),
            app,
            title,
            cpu: s.cpu,
            memory_used: s.memory_used,
            memory_total: s.memory_total,
            agent_cpu: s.own_cpu,
            agent_memory: s.own_memory,
            task,
        }
    }
    /// The state changed: tells the hub, and the frame on the screen and the tray icon.
    pub fn moved(&self) {
        self.tell(ToHub::Status { status: self.status() });
        crate::ui::refresh();
    }

    // ---- work ----

    /// Takes a request once. False for one that came before.
    pub fn first_time(&self, id: &str) -> bool {
        let mut s = self.seen.lock().unwrap();
        if s.iter().any(|x| x == id) {
            return false;
        }
        if s.len() >= 256 {
            s.pop_front();
        }
        s.push_back(id.into());
        true
    }
    /// Takes a request in. From here on it can be cancelled.
    pub fn begin(&self, j: Job) {
        // Somebody may be typing right now.
        if self.rules().pause_on_user
            && let Some(ms) = input::person_idle_ms()
        {
            self.person_at.fetch_max(now_us().saturating_sub(ms * 1000), SeqCst);
        }
        let j = Arc::new(j);
        self.open.lock().unwrap().push(j.clone());
        if let Some(q) = &*self.jobs.lock().unwrap() {
            let _ = q.send(j);
        }
        self.moved();
    }
    pub fn end(&self, id: &str) {
        self.open.lock().unwrap().retain(|j| j.id != id);
        self.waiting.store(false, SeqCst);
        input::release();
        self.moved();
    }
    pub fn busy(&self) -> bool {
        !self.open.lock().unwrap().is_empty()
    }
    /// The running work comes from the chat on this computer.
    pub fn chat_works(&self) -> bool {
        self.open.lock().unwrap().first().is_some_and(|j| j.chat.is_some())
    }
    pub fn who(&self) -> Option<String> {
        self.open.lock().unwrap().first().map(|j| j.who.clone())
    }
    fn finish(&self, id: Option<&str>, why: u8) {
        // The chat does not need the hub.
        for j in self.open.lock().unwrap().iter().filter(|j| id.is_none_or(|id| id == j.id) && (why != LOST || j.chat.is_none())) {
            let _ = j.over.compare_exchange(0, why, SeqCst, SeqCst);
        }
        self.ring();
    }
    pub fn cancel(&self, id: &str) {
        self.finish(Some(id), CANCELLED);
    }
    pub fn lost(&self) {
        self.manual.store(false, SeqCst);
        self.watched.store(false, SeqCst);
        self.finish(None, LOST);
        input::release();
    }
    /// Ends everything at once. Nothing is sent to Windows after this returns.
    pub fn stop(&self, by: &str) {
        let first = !self.stopped.swap(true, SeqCst);
        self.finish(None, STOPPED);
        input::release();
        if first {
            self.note("computer_emergency_stop", by);
        }
        self.moved();
    }
    pub fn resume(&self, person: bool) {
        if person {
            self.stopped.store(false, SeqCst);
        }
        self.paused.store(false, SeqCst);
        self.ring();
        self.moved();
    }
    pub fn pause(&self) {
        self.paused.store(true, SeqCst);
        input::release();
        self.ring();
        self.moved();
    }

    /// Whether the work may go on now. Does not wait.
    pub fn alive(&self, j: &Job) -> Res {
        match j.over.load(SeqCst) {
            CANCELLED => return fail("cancelled", "The request was cancelled."),
            LOST => return fail("cancelled", "The connection to the hub ended, so the work was stopped."),
            STOPPED => return fail("stopped", "A person stopped this computer."),
            _ => {}
        }
        if self.stopped.load(SeqCst) {
            return fail("stopped", "A person stopped this computer.");
        }
        if self.manual.load(SeqCst) {
            return fail("cancelled", "A person took control of this computer.");
        }
        if Instant::now() >= j.until {
            return fail("timeout", "The time for this request is over.");
        }
        Ok(())
    }
    fn quiet(&self) -> bool {
        let p = self.rules();
        let at = self.person_at.load(SeqCst);
        !p.pause_on_user || at == 0 || now_us().saturating_sub(at) >= u64::from(p.user_quiet_ms) * 1000
    }
    /// Waits while the work is paused or a person uses the computer. Returns how long that was.
    pub fn turn(&self, j: &Job) -> Res<Duration> {
        let started = Instant::now();
        let mut waited = false;
        loop {
            self.alive(j)?;
            let paused = self.paused.load(SeqCst);
            if !paused && self.quiet() {
                break;
            }
            if !waited {
                waited = true;
                input::release();
                self.waiting.store(!paused, SeqCst);
                self.moved();
            }
            let b = self.beat();
            self.listen(b, Duration::from_millis(100));
        }
        if waited {
            self.waiting.store(false, SeqCst);
            self.moved();
            return Ok(started.elapsed());
        }
        Ok(Duration::ZERO)
    }
}
