//! Runs lists of actions. Everything is decided here, on this computer: finding, waiting, checking and trying again.
use crate::{
    apps,
    browser::{Browser, Node},
    capture, chat, clip,
    input::{self, Event},
    picture,
    shared::{Fail, Job, Res, SHARED, fail},
    uia::{Element, Uia},
    win,
};
use hkcua_protocol::{Action, Button, Look, Mode, Note, Outcome, Request, Return, Shot, Step, Target, Test, Times, ToHub};
use serde_json::{Value, json};
use std::{
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{HWND, POINT},
    UI::WindowsAndMessaging::WindowFromPoint,
};

/// The connection to the agent's browser. Requests and looks use the same one.
static BROWSER: Mutex<Option<Browser>> = Mutex::new(None);
fn browser(limit: Duration) -> Option<MutexGuard<'static, Option<Browser>>> {
    let end = Instant::now() + limit;
    loop {
        match BROWSER.try_lock() {
            Ok(b) => return Some(b),
            Err(std::sync::TryLockError::Poisoned(p)) => {
                let mut b = p.into_inner();
                *b = None;
                BROWSER.clear_poison();
                return Some(b);
            }
            Err(_) if Instant::now() >= end => return None,
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
}

enum Found {
    Part(Element),
    Node(Node),
    Point(i32, i32),
}

const FIND: u64 = 5000;
/// Letters of a long text that are sent before the agent looks whether they arrived.
const BLOCK: usize = 64;

struct Run<'a> {
    uia: &'a Uia,
    job: &'a Job,
    mode: Mode,
    times: Times,
    notes: Vec<Note>,
    images: Vec<hkcua_protocol::Image>,
    /// The window that got the last input.
    front: Option<HWND>,
    /// Time that a person took. Waiting for a window lasts longer by this.
    lost: Duration,
    last_ok: bool,
}

fn us(t: Instant) -> u64 {
    t.elapsed().as_micros() as u64
}
fn has(all: &str, part: &str) -> bool {
    all.to_lowercase().contains(&part.to_lowercase())
}
fn short(s: &str) -> String {
    if s.chars().count() > 60 { s.chars().take(60).collect::<String>() + "…" } else { s.into() }
}
fn describe(t: &Target) -> String {
    let mut v = vec![];
    if let Some(r) = &t.reference {
        v.push(r.clone());
    }
    if let Some(r) = &t.role {
        v.push(r.clone());
    }
    if let Some(n) = &t.name {
        v.push(format!("\"{}\"", short(n)));
    }
    if let Some(i) = &t.id {
        v.push(format!("id {i}"));
    }
    if let Some(s) = &t.selector {
        v.push(format!("selector {}", short(s)));
    }
    v.join(" ")
}

pub fn run(uia: &Uia, job: &Job) -> Outcome {
    let started = Instant::now();
    // Nobody types there any more once it is the turn of the work.
    if SHARED.turn(job).is_ok() {
        chat::step_aside();
    }
    let r: &Request = &job.request;
    let of = r.actions.len() as u32;
    let mut x = Run { uia, job, mode: r.mode, times: Times::default(), notes: vec![], images: vec![], front: None, lost: Duration::ZERO, last_ok: true };
    let mut done = 0;
    let mut end = Ok(());
    for (i, s) in r.actions.iter().enumerate() {
        if of > 1 && job.chat.is_none() {
            SHARED.tell(ToHub::Progress { id: job.id.clone(), step: i as u32 + 1, of, label: s.action.name().into() });
        }
        // Windows shows its picture of the locked screen on the person's own desktop, so input would arrive there.
        end = if crate::unlock::locked() { fail("locked", "The computer is locked.") } else { x.step(s, &(i + 1).to_string()) };
        if end.is_err() {
            break;
        }
        done += 1;
    }
    let mut o = Outcome { ok: end.is_ok(), done, of, ..Outcome::default() };
    let stopped = matches!(&end, Err(f) if matches!(f.code, "cancelled" | "stopped" | "timeout"));
    if let Err(f) = end {
        o.error = Some(if of > 1 { format!("Action {} ({}): {}", done + 1, r.actions[done as usize].action.name(), f.message) } else { f.message });
        o.code = Some(f.code.into());
    }
    let see = SHARED.permissions().view;
    if r.return_state != Return::None && !stopped {
        x.settle(Duration::from_millis(80), Duration::from_millis(600));
        o.state = Some(match r.return_state {
            Return::Elements if see => look(uia, &Look { include: vec!["elements".into()], limit: Some(60), ..Look::default() }),
            _ => brief(),
        });
        if r.return_state == Return::Screenshot && see {
            match picture::shot(&Shot::default()) {
                Ok(i) => x.images.push(i),
                Err(f) => o.state.as_mut().expect("a state")["picture"] = json!(f.message),
            }
        }
    }
    for i in &x.images {
        x.times.capture += i.capture_us;
        x.times.encode += i.encode_us;
    }
    x.times.total = us(started);
    (o.notes, o.images, o.times) = (x.notes, x.images, x.times);
    o
}

/// The window in front, in few words.
fn brief() -> Value {
    let Some(w) = win::front() else { return json!({"app": "", "title": ""}) };
    let mut v = json!({"app": win::program(w), "title": win::title(w)});
    if let Some(mut b) = browser(Duration::from_millis(100))
        && let Some(b) = b.as_mut().filter(|b| b.in_front())
        && let Ok(p) = b.place(&short_time())
    {
        v["url"] = p["url"].clone();
    }
    v
}
/// For questions outside a request: at most a few seconds.
fn short_time() -> impl Fn() -> Res {
    let end = Instant::now() + Duration::from_secs(8);
    move || if Instant::now() < end { Ok(()) } else { fail("timeout", "It took too long.") }
}

/// The answer to `computer_state`.
pub fn look(uia: &Uia, l: &Look) -> Value {
    let wants = |k: &str| l.include.iter().any(|i| i == k);
    let mut v = json!({});
    let w = match &l.window {
        Some(t) => match win::by_title(t) {
            Some(w) => Some(w),
            None => {
                v["error"] = json!(format!("There is no window with \"{t}\" in its title."));
                None
            }
        },
        None => win::front(),
    };
    if wants("windows") {
        v["windows"] = json!(win::list().into_iter().take(40).map(win::line).collect::<Vec<_>>());
    } else if let Some(w) = w {
        v["window"] = json!({"app": win::program(w), "title": win::title(w)});
    }
    if wants("monitors") {
        v["monitors"] = json!(crate::sys::monitors());
    }
    let limit = l.limit.unwrap_or(80).clamp(1, 1000) as usize;
    let mut page = false;
    if (wants("browser") || wants("elements")) && SHARED.permissions().browser {
        match browser(Duration::from_secs(3)) {
            Some(mut b) => {
                if let Some(c) = b.as_mut().filter(|b| wants("browser") || w.is_some_and(|w| win::pid(w) == b.pid)) {
                    let alive = short_time();
                    let r = c.tabs(&alive).and_then(|t| {
                        let mut p = c.outline(l.filter.as_deref(), limit, &alive)?;
                        if t.len() > 1 {
                            p["tabs"] = json!(t.iter().map(|t| json!({"title": short(&t.1), "url": t.2})).collect::<Vec<_>>());
                        }
                        Ok(p)
                    });
                    match r {
                        Ok(p) => {
                            v["page"] = p;
                            page = true;
                        }
                        Err(f) => v["page"] = json!({"error": f.message}),
                    }
                }
            }
            None => v["page"] = json!({"error": "The browser is busy."}),
        }
    }
    if wants("elements")
        && !page
        && let Some(w) = w
    {
        match win::check(w).and_then(|()| uia.outline(w, l.filter.as_deref(), limit)) {
            Ok((lines, n)) => {
                if n > lines.len() {
                    v["more"] = json!(n - lines.len());
                }
                v["elements"] = json!(lines.join("\n"));
            }
            Err(f) => v["elements_error"] = json!(f.message),
        }
    }
    v
}

impl Run<'_> {
    // ---- time ----

    /// Goes on when the work may go on. Brings the window back when a person changed it in between.
    fn turn(&mut self) -> Res {
        let waited = SHARED.turn(self.job)?;
        if !waited.is_zero() {
            self.lost += waited;
            if let Some(w) = self.front.filter(|w| win::exists(*w))
                && win::front().is_none_or(|f| win::root(f) != win::root(w))
            {
                win::focus(w)?;
            }
        }
        Ok(())
    }
    /// Asks again whenever something changes, until there is an answer or the time is over.
    fn until<T>(&mut self, limit: u64, mut f: impl FnMut(&mut Self) -> Res<Option<T>>) -> Res<Option<T>> {
        let started = Instant::now();
        let lost = self.lost;
        // Not every change makes an event, so it also asks now and then, less and less often.
        let mut pause = 15;
        loop {
            self.turn()?;
            let beat = SHARED.beat();
            if let Some(v) = f(self)? {
                return Ok(Some(v));
            }
            if started.elapsed() >= Duration::from_millis(limit) + (self.lost - lost) {
                return Ok(None);
            }
            let t = Instant::now();
            SHARED.listen(beat, Duration::from_millis(pause));
            if t.elapsed() < Duration::from_millis(8) {
                std::thread::sleep(Duration::from_millis(8));
            }
            pause = (pause * 3 / 2).min(250);
            self.times.wait += us(t);
        }
    }
    /// Waits until the screen has been quiet for a while.
    fn settle(&mut self, quiet: Duration, limit: Duration) -> bool {
        let t = Instant::now();
        let r = loop {
            let since = Duration::from_micros(crate::shared::now_us().saturating_sub(SHARED.changed_at.load(std::sync::atomic::Ordering::SeqCst)));
            // What was sent just now needs a moment to have an effect.
            if since >= quiet && t.elapsed() >= quiet {
                break true;
            }
            if t.elapsed() >= limit || SHARED.alive(self.job).is_err() {
                break false;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        self.times.wait += us(t);
        r
    }

    // ---- finding ----

    fn page<T>(&mut self, f: impl FnOnce(&mut Browser, &dyn Fn() -> Res) -> Res<T>) -> Res<T> {
        if !SHARED.permissions().browser {
            return fail("not_allowed", "Controlling the browser is not allowed on this computer.");
        }
        let job = self.job;
        let alive = || SHARED.alive(job);
        let Some(mut b) = browser(Duration::from_secs(10)) else { return fail("browser", "The browser is busy.") };
        let Some(c) = b.as_mut() else { return fail("browser", "No page is open. Use browser_open first.") };
        let r = f(c, &alive);
        if matches!(&r, Err(e) if e.message.starts_with("The connection to the browser ended")) {
            *b = None;
        }
        r
    }
    fn page_in_front(&self) -> bool {
        browser(Duration::from_millis(500)).is_some_and(|b| b.as_ref().is_some_and(Browser::in_front))
    }
    /// Looks once.
    fn find_now(&mut self, t: &Target) -> Res<Option<Found>> {
        if let Some((x, y)) = t.point() {
            return Ok(Some(Found::Point(x, y)));
        }
        if self.mode == Mode::Vision {
            return fail("invalid_request", "With mode vision a target has x and y.");
        }
        let started = Instant::now();
        let of_page = t.reference.as_ref().is_some_and(|r| browser(Duration::from_secs(1)).is_some_and(|b| b.as_ref().is_some_and(|b| b.has(r))));
        let must = t.selector.is_some() || of_page || self.mode == Mode::Browser;
        let may = matches!(self.mode, Mode::Auto | Mode::Workflow)
            && t.reference.is_none()
            && t.window.is_none()
            && SHARED.permissions().browser
            && self.page_in_front();
        if must || may {
            let r = self.page(|b, alive| b.find(t, alive));
            match r {
                Ok(Some(n)) => {
                    self.times.find += us(started);
                    self.times.finds += 1;
                    return Ok(Some(Found::Node(n)));
                }
                Err(e) if must || matches!(e.code, "cancelled" | "stopped" | "timeout") => return Err(e),
                Ok(None) if must => return Ok(None),
                // The buttons of the browser itself are not part of the page.
                _ => {}
            }
        }
        let w = match &t.window {
            Some(title) => match win::by_title(title) {
                Some(w) => w,
                None => return Ok(None),
            },
            None => match win::front() {
                Some(w) => w,
                None => return Ok(None),
            },
        };
        if t.reference.is_none() {
            win::check(w)?;
        }
        let r = self.uia.find(w, t)?;
        if let Some((e, known)) = r {
            if known {
                self.times.cached += us(started);
                self.times.cached_finds += 1;
            } else {
                self.times.find += us(started);
                self.times.finds += 1;
            }
            return Ok(Some(Found::Part(e)));
        }
        Ok(None)
    }
    fn find(&mut self, t: &Target, limit: u64, usable: bool) -> Res<Found> {
        let mut why = None;
        let r = self.until(limit, |x| {
            match x.find_now(t) {
                Ok(Some(Found::Part(e))) if usable && !e.enabled => why = Some(format!("{} is disabled.", describe(t))),
                Ok(Some(Found::Node(n))) if usable && !n.enabled => why = Some(format!("{} is disabled.", describe(t))),
                Ok(f) => return Ok(f),
                // A window that is just opening or closing may not answer for a moment.
                Err(f) if f.code == "failed" => why = Some(f.message),
                Err(f) => return Err(f),
            }
            Ok(None)
        })?;
        match (r, why) {
            (Some(f), _) => Ok(f),
            (None, Some(w)) => fail("failed", w),
            (None, None) => {
                let at = t.window.clone().or_else(|| win::front().map(win::title)).unwrap_or_default();
                fail("not_found", format!("There is no {} in \"{}\".", describe(t), short(&at)))
            }
        }
    }

    // ---- input ----

    fn send(&mut self, e: &[Event]) -> Res {
        self.turn()?;
        // Another window can come to the front at any time, also one that may not get any input.
        self.front = Some(input::check_front()?);
        self.times.input += input::send(e, false)?;
        self.times.inputs += 1;
        Ok(())
    }
    /// Brings the window of a part to the front, unless it is a menu or list that would close then.
    fn raise(&mut self, w: HWND) -> Res {
        self.turn()?;
        win::check(w)?;
        let Some(f) = win::front() else { return win::focus(w) };
        if win::root(f) == win::root(w) || (win::pid(f) == win::pid(w) && !win::list().contains(&w)) {
            return Ok(());
        }
        win::focus(w)
    }
    /// The point to click on a part, when a person could click there too.
    fn spot(&mut self, e: Element) -> Res<(Element, Option<(i32, i32)>)> {
        self.raise(e.window)?;
        let mut e = e;
        if e.offscreen {
            e.show();
            let t = Target { reference: Some(Uia::number(&e)), ..Target::default() };
            if let Some((n, _)) = self.uia.find(e.window, &t)? {
                e = n;
            }
        }
        let free = |p: (i32, i32)| {
            chat::clear(p.0, p.1);
            let at = unsafe { WindowFromPoint(POINT { x: p.0, y: p.1 }) };
            win::root(at) == win::root(e.window) || win::pid(at) == win::pid(e.window)
        };
        let p = if e.offscreen { None } else { e.middle().filter(|p| free(*p)) };
        Ok((e, p))
    }
    /// A point on the screen that an app named. The program there has to be an allowed one.
    fn check_point(&mut self, x: i32, y: i32) -> Res {
        self.turn()?;
        chat::clear(x, y);
        let w = unsafe { WindowFromPoint(POINT { x, y }) };
        if w.is_invalid() {
            return fail("invalid_request", format!("There is nothing at {x}, {y}."));
        }
        let top = win::root(w);
        win::check(top)?;
        Ok(())
    }

    fn click(&mut self, t: &Target, button: Button, count: u32, hold: &[String], limit: u64) -> Res {
        let mut keys = vec![];
        for h in hold {
            match input::code(h) {
                Some(k @ (0x10..=0x12)) => keys.push(k),
                _ => return fail("invalid_request", "hold takes ctrl, shift and alt"),
            }
        }
        let (x, y) = match self.find(t, limit, true)? {
            Found::Node(n) => {
                let name = match button {
                    Button::Left => "left",
                    Button::Right => "right",
                    Button::Middle => "middle",
                };
                let flags = keys
                    .iter()
                    .map(|k| match k {
                        0x12 => 1,
                        0x11 => 2,
                        _ => 8,
                    })
                    .sum();
                return self.on_page(limit, |b, alive| b.click(&n, name, count, flags, alive));
            }
            Found::Point(x, y) => {
                self.check_point(x, y)?;
                (x, y)
            }
            Found::Part(e) => match self.spot(e)? {
                (_, Some(p)) => p,
                (e, None) if button == Button::Left && count == 1 && keys.is_empty() => {
                    self.turn()?;
                    return e.press();
                }
                (e, None) => return fail("failed", format!("\"{}\" is not where it can be clicked.", short(&e.name))),
            },
        };
        let mut v = vec![Event::Move(x, y)];
        v.extend(keys.iter().map(|k| Event::Key(*k, true)));
        for _ in 0..count {
            v.extend([Event::Button(button, true), Event::Button(button, false)]);
        }
        v.extend(keys.iter().rev().map(|k| Event::Key(*k, false)));
        self.turn()?;
        // Unlike a key, a click goes to the window below the pointer, and that one was checked.
        self.times.input += input::send(&v, false)?;
        self.times.inputs += 1;
        self.front = win::front();
        Ok(())
    }
    /// Tries something on a page until nothing covers it.
    fn on_page(&mut self, limit: u64, mut f: impl FnMut(&mut Browser, &dyn Fn() -> Res) -> Res<Result<(), String>>) -> Res {
        let mut why = String::new();
        let r = self.until(limit, |x| match x.page(&mut f)? {
            Ok(()) => Ok(Some(())),
            Err(w) => {
                why = w;
                Ok(None)
            }
        })?;
        if r.is_some() { Ok(()) } else { fail("failed", why) }
    }

    fn type_text(&mut self, text: &str, t: Option<&Target>, clear: bool, enter: bool, limit: u64) -> Res<Option<Value>> {
        let found = t.map(|t| self.find(t, limit, true)).transpose()?;
        let mut into = None;
        match found {
            Some(Found::Node(n)) => {
                self.turn()?;
                self.page(|b, alive| {
                    b.focus(&n, clear, alive)?;
                    if clear && text.is_empty() {
                        b.key(&[0x2E], alive)?;
                    } else {
                        b.insert(text, alive)?;
                    }
                    if enter { b.key(&[0x0D], alive) } else { Ok(()) }
                })?;
                return Ok(None);
            }
            Some(Found::Part(e)) => {
                self.raise(e.window)?;
                if !e.focused() {
                    e.focus();
                    // The focus moves in the other program, which may take a moment.
                    if self.until(300, |_| Ok(e.focused().then_some(())))?.is_none() {
                        let (_, p) = self.spot(e.clone())?;
                        let Some((x, y)) = p else { return fail("failed", format!("\"{}\" did not take the focus.", short(&e.name))) };
                        self.send(&[Event::Move(x, y), Event::Button(Button::Left, true), Event::Button(Button::Left, false)])?;
                    }
                }
                into = Some(e);
            }
            Some(Found::Point(x, y)) => {
                self.check_point(x, y)?;
                self.send(&[Event::Move(x, y), Event::Button(Button::Left, true), Event::Button(Button::Left, false)])?;
            }
            None => {
                self.front = Some(input::check_front()?);
            }
        }
        if clear {
            let mut v = input::Chord(vec![0x11, 0x41]).events();
            let delete = [Event::Key(0x2E, true), Event::Key(0x2E, false)];
            v.extend(delete);
            self.send(&v)?;
            let e = into.clone().or_else(|| self.uia.focused());
            if let Some(e) = e.filter(|e| !e.password && matches!(e.role_name(), "edit" | "document" | "combobox"))
                && self.until(300, |_| Ok(e.text().map_or(true, |t| t.trim().is_empty()).then_some(())))?.is_none()
            {
                // Older fields with several lines do not know Ctrl+A.
                let mut v = input::Chord(vec![0x11, 0x24]).events();
                v.extend(input::Chord(vec![0x11, 0x10, 0x23]).events());
                v.extend(delete);
                self.send(&v)?;
            }
        }
        let all = input::text(text);
        // A program shows keys more slowly than they are sent. A long text waits for it now and then, so that a stop
        // does not leave thousands of letters behind that still appear.
        let mut field = if all.len() > BLOCK { into.clone().or_else(|| self.uia.focused()).filter(|e| !e.password) } else { None };
        // Fields differ in how they count line breaks and spaces at the end.
        let count = |t: &str| t.chars().filter(|c| !c.is_whitespace()).count();
        let length = |e: &Element| e.text().map_or(0, |t| count(&t));
        let mut before = 0;
        if let Some(e) = &field {
            if clear {
                self.until(1000, |_| Ok((length(e) == 0).then_some(())))?;
            }
            before = length(e);
        }
        let lines = text.replace("\r\n", "\n");
        let mut sent = lines.chars();
        let late = into.clone().or_else(|| self.uia.focused()).filter(|e| !e.password && e.late());
        let all = if let Some(e) = &late {
            self.type_late(e, &lines, &all)?;
            vec![]
        } else {
            all
        };
        for block in all.chunks(BLOCK) {
            for part in block.chunks(32) {
                self.send(&part.concat())?;
            }
            if let Some(e) = &field {
                before += count(&sent.by_ref().take(block.len()).collect::<String>());
                let want = before.saturating_sub(4);
                if self.until(1000, |_| Ok((length(e) >= want).then_some(())))?.is_none() {
                    field = None;
                }
            }
        }
        // Looks whether it arrived. Fields that change what is typed are only reported.
        let mut note = None;
        let e = into.or_else(|| self.uia.focused());
        if let Some(e) = e.filter(|e| !e.password && !text.trim().is_empty()) {
            let plain = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
            let want = plain(text);
            // A long text is only compared at its end.
            let tail: String = want.chars().rev().take(200).collect::<Vec<_>>().into_iter().rev().collect();
            let wait = 400;
            let there = self.until(wait, |_| Ok(e.text().ok().filter(|v| *v == e.name && e.value.is_none() || plain(v).contains(&tail)).map(drop)))?;
            if there.is_none() && matches!(e.role_name(), "edit" | "document" | "combobox") {
                note = Some(json!(format!("The field shows \"{}\" now.", short(&e.text().unwrap_or_default()))));
            } else if there.is_none() {
                note = Some(json!(format!("Typed while {} \"{}\" had the focus, which shows no text.", e.role_name(), short(&e.name))));
            }
        }
        if enter {
            self.send(&[Event::Key(0x0D, true), Event::Key(0x0D, false)])?;
        }
        Ok(note)
    }

    /// Types so that each letter has arrived before the next one. A long text goes into an empty field at once.
    fn type_late(&mut self, e: &Element, text: &str, all: &[Vec<Event>]) -> Res {
        let length = || e.text().map_or(0, |t| t.trim_end_matches('\n').chars().count());
        if all.len() > 40 && length() == 0 && e.set_value(text).unwrap_or(false) {
            let want = text.trim_end_matches('\n').chars().count();
            if self.until(500, |_| Ok((length() >= want).then_some(())))?.is_some() {
                return self.send(&input::Chord(vec![0x11, 0x23]).events());
            }
        }
        let count = || e.text().map_or(0, |t| t.chars().count());
        let mut seen = count();
        let (mut readable, mut grew) = (true, false);
        for one in all {
            self.send(one)?;
            let mut t = Instant::now();
            let mut again = false;
            while readable {
                self.turn()?;
                let now = count();
                if now > seen {
                    seen = now;
                    grew = true;
                    break;
                }
                // Such a program may be busy for seconds just after its start, and may then drop a letter.
                if t.elapsed() > Duration::from_secs(3) && win::answers(e.window) {
                    if grew && !again {
                        again = true;
                        self.send(one)?;
                        t = Instant::now();
                    } else {
                        readable = false;
                    }
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            if !readable {
                std::thread::sleep(Duration::from_millis(20));
            }
            self.times.wait += us(t);
        }
        Ok(())
    }

    // ---- conditions ----

    fn holds(&mut self, t: &Test) -> Res<bool> {
        let mut ok = true;
        if let Some(w) = &t.window {
            ok &= win::by_title(w).is_some();
        }
        if let Some(w) = &t.active_window {
            ok &= win::front().is_some_and(|f| has(&win::title(f), w));
        }
        if let Some(a) = &t.app {
            ok &= win::front().is_some_and(|f| has(&win::program(f), a));
        }
        if let Some(l) = t.last_ok {
            ok &= self.last_ok == l;
        }
        if ok && let Some(u) = &t.url {
            ok &= self.page(|b, alive| b.place(alive)).is_ok_and(|p| has(p["url"].as_str().unwrap_or_default(), u));
        }
        if ok && let Some(e) = &t.element {
            let f = match self.find_now(e) {
                Ok(f) => f,
                Err(f) if matches!(f.code, "failed" | "stale" | "browser") => None,
                Err(f) => return Err(f),
            };
            ok = match f {
                None => false,
                Some(f) => {
                    let enabled = match &f {
                        Found::Part(e) => e.enabled,
                        Found::Node(n) => n.enabled,
                        Found::Point(..) => true,
                    };
                    let text = match &t.text {
                        Some(want) => has(&self.text_of(&f).unwrap_or_default(), want),
                        None => true,
                    };
                    text && t.enabled.is_none_or(|x| x == enabled)
                }
            };
        }
        if ok && let Some(n) = &t.not {
            ok = !self.holds(n)?;
        }
        Ok(ok)
    }
    fn text_of(&mut self, f: &Found) -> Res<String> {
        match f {
            Found::Part(e) => e.text(),
            Found::Node(n) => self.page(|b, alive| b.text(n, alive)),
            Found::Point(..) => fail("invalid_request", "Reading needs a name, role, id, ref or selector"),
        }
    }

    // ---- actions ----

    fn step(&mut self, s: &Step, at: &str) -> Res {
        self.turn()?;
        let name = s.action.name();
        let note = |x: &mut Self, n: Note| x.notes.push(Note { step: at.into(), action: name.into(), ..n });
        if !SHARED.permissions().allows(s.action.need()) {
            return fail("not_allowed", format!("{name} is not allowed on this computer."));
        }
        if let Some(t) = &s.when
            && !self.holds(t)?
        {
            note(self, Note { skipped: true, ..Note::default() });
            return Ok(());
        }
        let mut left = s.retries;
        loop {
            match self.act(&s.action, s.timeout_ms, at) {
                Ok(r) => {
                    self.last_ok = true;
                    if r.is_some() {
                        note(self, Note { result: r, ..Note::default() });
                    }
                    return Ok(());
                }
                // Neither trying again nor going on makes sense when the whole request ended.
                Err(f) if matches!(f.code, "cancelled" | "stopped" | "locked") || SHARED.alive(self.job).is_err() => return Err(f),
                Err(_) if left > 0 => {
                    left -= 1;
                    crate::uia::forget();
                    self.settle(Duration::from_millis(150), Duration::from_millis(1000));
                }
                Err(f) => {
                    self.last_ok = false;
                    if !s.optional {
                        return Err(f);
                    }
                    note(self, Note { error: Some(f.message), ..Note::default() });
                    return Ok(());
                }
            }
        }
    }
    fn steps(&mut self, all: &[Step], at: &str) -> Res {
        for (i, s) in all.iter().enumerate() {
            self.step(s, &format!("{at}.{}", i + 1))?;
        }
        Ok(())
    }

    fn act(&mut self, a: &Action, timeout: Option<u64>, at: &str) -> Res<Option<Value>> {
        let limit = |default: u64| timeout.unwrap_or(default).min(3_600_000);
        match a {
            Action::OpenApp { name, args, wait } => {
                let before = win::visible();
                let s = apps::open(name, args)?;
                if !wait {
                    return Ok(None);
                }
                // The first start of a program can take long on a slow computer.
                let w = self.until(limit(30_000), |_| {
                    let all = win::list();
                    let own = |w: &HWND| (s.pid != 0 && win::pid(*w) == s.pid) || s.exe.as_ref().is_some_and(|e| win::program(*w) == *e);
                    // A program that runs already may show its window again instead of a new one.
                    let best = all.iter().find(|w| own(w) && (!before.contains(w) || win::front() == Some(**w)));
                    let best = best.or_else(|| all.iter().find(|w| !before.contains(w) && has(&win::title(**w), name))).copied();
                    // Store apps and small starters have other names than their windows.
                    Ok(best.or_else(|| {
                        win::front().filter(|f| {
                            !before.contains(f)
                                && win::list().contains(f)
                                && s.exe
                                    .as_ref()
                                    .is_none_or(|_| s.pid != 0 && win::pid(*f) != s.pid && has(&win::program(*f), win::base(name).trim_end_matches(".exe")))
                        })
                    }))
                })?;
                let Some(w) = w else { return fail("timeout", format!("{name} was started, but it shows no window.")) };
                win::focus(w)?;
                self.front = Some(w);
                // A window may be there before the part that takes the keys. Text typed too early would be lost.
                let since = Instant::now();
                self.until(limit(5000).min(5000), |x| {
                    let ready = x.uia.focused().is_some_and(|e| win::root(e.window) == win::root(w) && !matches!(e.role_name(), "window" | "pane"));
                    let still = since.elapsed().as_millis() > 500
                        && crate::shared::now_us().saturating_sub(SHARED.changed_at.load(std::sync::atomic::Ordering::SeqCst)) > 500_000
                        && win::answers(w);
                    Ok((ready || still).then_some(()))
                })?;
                Ok(None)
            }
            Action::CloseApp { name, force } => {
                let all = win::of_program(name);
                if all.is_empty() {
                    return fail("not_found", format!("{name} has no window."));
                }
                for w in &all {
                    win::arrange(*w, hkcua_protocol::WindowOp::Close, [None; 4])?;
                }
                let wait = if *force { 1500 } else { limit(5000) };
                let gone = self.until(wait, |_| Ok(all.iter().all(|w| !win::exists(*w)).then_some(())))?;
                if gone.is_none() {
                    if !force {
                        let t = win::front().map(win::title).unwrap_or_default();
                        return fail("failed", format!("{name} is still open. It may ask something: \"{}\" is in front.", short(&t)));
                    }
                    let mut pids: Vec<u32> = all.iter().filter(|w| win::exists(**w)).map(|w| win::owner(*w)).collect();
                    pids.dedup();
                    pids.into_iter().try_for_each(win::kill)?;
                }
                Ok(None)
            }
            Action::WaitForWindow { title, gone } => {
                let r = self.until(limit(10_000), |_| Ok((win::by_title(title).is_some() != *gone).then_some(())))?;
                match (r, gone) {
                    (Some(()), _) => Ok(None),
                    (None, true) => fail("timeout", format!("\"{title}\" is still open.")),
                    (None, false) => fail("timeout", format!("No window with \"{title}\" in its title appeared.")),
                }
            }
            Action::FocusWindow { title } => {
                let w = self.window(Some(title), limit(FIND))?;
                win::focus(w)?;
                self.front = Some(w);
                Ok(None)
            }
            Action::Window { op, title, x, y, width, height } => {
                let w = self.window(title.as_deref(), limit(FIND))?;
                win::arrange(w, *op, [*x, *y, *width, *height])?;
                Ok(None)
            }
            Action::Find { target } => Ok(Some(match self.find(target, limit(FIND), false)? {
                Found::Part(e) => {
                    let r = Uia::number(&e);
                    json!({"ref": r, "is": e.line(&r), "area": [e.rect.left, e.rect.top, e.rect.right - e.rect.left, e.rect.bottom - e.rect.top]})
                }
                Found::Node(n) => {
                    let r = self.page(|b, _| Ok(b.number(&n)))?;
                    json!({"ref": r, "role": n.role, "name": n.name})
                }
                Found::Point(x, y) => json!({"x": x, "y": y}),
            })),
            Action::Click { target, button, count, hold } => self.click(target, *button, *count, hold, limit(FIND)).map(|()| None),
            Action::MoveMouse { target } => {
                let p = match self.find(target, limit(FIND), false)? {
                    Found::Node(n) => return self.on_page(limit(FIND), |b, alive| b.hover(&n, alive)).map(|()| None),
                    Found::Point(x, y) => (x, y),
                    Found::Part(e) => match self.spot(e)? {
                        (_, Some(p)) => p,
                        (e, None) => return fail("failed", format!("\"{}\" cannot be seen.", short(&e.name))),
                    },
                };
                self.check_point(p.0, p.1)?;
                self.send(&[Event::Move(p.0, p.1)])?;
                Ok(None)
            }
            Action::Drag { from, to } => {
                let mut p = [(0, 0); 2];
                for (i, t) in [from, to].into_iter().enumerate() {
                    p[i] = match self.find(t, limit(FIND), false)? {
                        Found::Point(x, y) => (x, y),
                        Found::Part(e) => match self.spot(e)? {
                            (_, Some(p)) => p,
                            (e, None) => return fail("failed", format!("\"{}\" cannot be seen.", short(&e.name))),
                        },
                        Found::Node(_) => return fail("invalid_request", "Dragging in a page takes x and y, or mode native"),
                    };
                    self.check_point(p[i].0, p[i].1)?;
                }
                self.send(&[Event::Move(p[0].0, p[0].1), Event::Button(Button::Left, true)])?;
                let r = (|| {
                    for i in 1..=12 {
                        // Programs only see a drag when the pointer moves through several places.
                        std::thread::sleep(Duration::from_millis(8));
                        let at = |a: i32, b: i32| a + (b - a) * i / 12;
                        self.send(&[Event::Move(at(p[0].0, p[1].0), at(p[0].1, p[1].1))])?;
                    }
                    std::thread::sleep(Duration::from_millis(15));
                    self.send(&[Event::Button(Button::Left, false)])
                })();
                if r.is_err() {
                    input::release();
                }
                r.map(|()| None)
            }
            Action::Scroll { target, dy, dx } => {
                let f = target.as_ref().map(|t| self.find(t, limit(FIND), false)).transpose()?;
                if matches!(f, Some(Found::Node(_))) || self.mode == Mode::Browser {
                    let n = f.and_then(|f| if let Found::Node(n) = f { Some(n) } else { None });
                    return self.page(|b, alive| b.wheel(n.as_ref(), *dx, *dy, alive)).map(|()| None);
                }
                let p = match f {
                    Some(Found::Point(x, y)) => (x, y),
                    Some(Found::Part(e)) => match self.spot(e)? {
                        (_, Some(p)) => p,
                        (e, None) => return fail("failed", format!("\"{}\" cannot be seen.", short(&e.name))),
                    },
                    _ => {
                        let r = win::area(input::check_front()?);
                        (i32::midpoint(r.left, r.right), i32::midpoint(r.top, r.bottom))
                    }
                };
                self.check_point(p.0, p.1)?;
                let n = |v: i32| v.clamp(-100, 100) * input::WHEEL;
                self.send(&[Event::Move(p.0, p.1), Event::Wheel { dx: n(*dx), dy: -n(*dy) }])?;
                Ok(None)
            }
            Action::Type { text, target, clear, enter } => {
                if target.is_none() && self.mode == Mode::Browser {
                    self.turn()?;
                    return self
                        .page(|b, alive| {
                            if *clear {
                                b.key(&[0x11, 0x41], alive)?;
                                b.key(&[0x2E], alive)?;
                            }
                            b.insert(text, alive)?;
                            if *enter { b.key(&[0x0D], alive) } else { Ok(()) }
                        })
                        .map(|()| None);
                }
                self.type_text(text, target.as_ref(), *clear, *enter, limit(FIND))
            }
            Action::Key { keys, count } => {
                let all = input::chords(keys)?;
                all.iter().try_for_each(input::Chord::check)?;
                for _ in 0..*count {
                    for c in &all {
                        if self.mode == Mode::Browser {
                            self.turn()?;
                            self.page(|b, alive| b.key(&c.0, alive))?;
                        } else {
                            self.send(&c.events())?;
                        }
                    }
                }
                Ok(None)
            }
            Action::SetValue { target, value } => self.set_value(target, value, limit(FIND)).map(|()| None),
            Action::Toggle { target, on } => {
                match self.find(target, limit(FIND), true)? {
                    Found::Part(e) => {
                        win::check(e.window)?;
                        self.turn()?;
                        e.toggle(*on)?;
                    }
                    Found::Node(n) => {
                        // A page that has only just appeared can lose a click, so the same again while it stays as it was.
                        let mut n = n;
                        let mut tries = 0;
                        while n.on != Some(*on) {
                            if tries == 3 {
                                return fail("failed", format!("{} did not change.", describe(target)));
                            }
                            tries += 1;
                            self.on_page(limit(FIND), |b, alive| b.click(&n, "left", 1, 0, alive))?;
                            let changed = self.until(1000, |x| Ok(matches!(x.find_now(target)?, Some(Found::Node(n)) if n.on == Some(*on)).then_some(())))?;
                            if changed.is_some() {
                                break;
                            }
                            match self.find(target, limit(FIND), true)? {
                                Found::Node(now) => n = now,
                                _ => return fail("failed", format!("{} did not change.", describe(target))),
                            }
                        }
                    }
                    Found::Point(..) => return fail("invalid_request", "toggle needs a name, role, id, ref or selector"),
                }
                Ok(None)
            }
            Action::Read { target } => {
                let f = self.find(target, limit(FIND), false)?;
                Ok(Some(json!(self.text_of(&f)?)))
            }
            Action::WaitFor { test } => {
                if self.until(limit(10_000), |x| Ok(x.holds(test)?.then_some(())))?.is_some() {
                    Ok(None)
                } else {
                    fail("timeout", "What wait_for waits for did not happen.")
                }
            }
            Action::Verify { test } => {
                if self.until(limit(1000), |x| Ok(x.holds(test)?.then_some(())))?.is_some() {
                    Ok(None)
                } else {
                    fail("failed", "verify: it is not so.")
                }
            }
            Action::WaitIdle { quiet_ms } => {
                if self.page_in_front() {
                    self.until(limit(10_000), |x| Ok(x.page(|b, alive| b.ready(alive))?.then_some(())))?;
                }
                let quiet = Duration::from_millis(quiet_ms.unwrap_or(300).clamp(20, 10_000));
                self.settle(quiet, Duration::from_millis(limit(10_000)));
                Ok(None)
            }
            Action::Wait { ms } => {
                let end = Instant::now() + Duration::from_millis(*ms);
                while Instant::now() < end {
                    self.turn()?;
                    let b = SHARED.beat();
                    let t = Instant::now();
                    SHARED.listen(b, end.saturating_duration_since(t).min(Duration::from_millis(250)));
                    if t.elapsed() < Duration::from_millis(5) {
                        std::thread::sleep(end.saturating_duration_since(Instant::now()).min(Duration::from_millis(5)));
                    }
                    self.times.wait += us(t);
                }
                Ok(None)
            }
            Action::ClipboardGet => Ok(Some(json!(clip::get()?))),
            Action::ClipboardSet { text } => clip::set(text).map(|()| None),
            Action::BrowserOpen { url, browser: name, new_tab } => {
                let job = self.job;
                let alive = || SHARED.alive(job);
                let limit = Duration::from_millis(limit(30_000));
                let Some(mut b) = browser(Duration::from_secs(10)) else { return fail("browser", "The browser is busy.") };
                // Another browser, or one that was closed in the meantime.
                let other = b.as_mut().is_some_and(|b| name.as_ref().is_some_and(|n| *n != b.program) || b.tabs(&alive).is_err());
                if b.is_none() || other {
                    *b = None;
                    *b = Some(Browser::open(name.as_deref(), &alive)?);
                }
                let c = b.as_mut().expect("a browser");
                let v = c.go(url.as_deref(), *new_tab, limit, &alive)?;
                // Its window comes to the front, so that people see what happens.
                let (pid, w) = (c.pid, c.window());
                drop(b);
                if w.is_none()
                    && let Some(w) = win::list().into_iter().find(|w| win::pid(*w) == pid)
                {
                    let _ = win::focus(w);
                }
                Ok(Some(v))
            }
            Action::BrowserTabs => {
                let t = self.page(|b, alive| b.tabs(alive))?;
                Ok(Some(json!(t.iter().map(|t| json!({"title": t.1, "url": t.2})).collect::<Vec<_>>())))
            }
            Action::BrowserTab { tab, close } => self.page(|b, alive| b.tab(tab, *close, alive)).map(Some),
            Action::BrowserBack => self.page(|b, alive| b.back(alive)).map(Some),
            Action::BrowserEval { script } => {
                self.turn()?;
                let limit = Duration::from_millis(limit(10_000));
                self.page(|b, alive| b.script(script, limit, alive)).map(Some)
            }
            Action::Screenshot { region } => {
                self.settle(Duration::from_millis(50), Duration::from_millis(400));
                let i = picture::shot(&Shot { region: *region, ..Shot::default() })?;
                if self.images.len() >= 10 {
                    return fail("invalid_request", "At most 10 pictures in one request");
                }
                let v = json!({"picture": self.images.len() + 1, "area": i.area});
                self.images.push(i);
                Ok(Some(v))
            }
            Action::If { test, then, otherwise } => {
                let r = if self.holds(test)? { then } else { otherwise };
                self.steps(r, at).map(|()| None)
            }
            Action::Repeat { times, while_, steps } => {
                for i in 0..*times {
                    if let Some(t) = while_
                        && !self.holds(t)?
                    {
                        break;
                    }
                    self.steps(steps, &format!("{at}.{}", i + 1))?;
                }
                Ok(None)
            }
        }
    }

    fn window(&mut self, title: Option<&str>, limit: u64) -> Res<HWND> {
        let Some(t) = title else {
            return win::front().ok_or_else(|| Fail { code: "not_found", message: "No window is in front.".into() });
        };
        self.until(limit, |_| Ok(win::by_title(t)))?
            .ok_or_else(|| Fail { code: "not_found", message: format!("There is no window with \"{t}\" in its title.") })
    }

    fn set_value(&mut self, t: &Target, value: &str, limit: u64) -> Res {
        let e = match self.find(t, limit, true)? {
            Found::Node(n) => {
                self.turn()?;
                return self.page(|b, alive| b.set(&n, value, alive));
            }
            Found::Point(..) => return fail("invalid_request", "set_value needs a name, role, id, ref or selector"),
            Found::Part(e) => e,
        };
        win::check(e.window)?;
        self.turn()?;
        // Many programs do not notice when the value of a list is set. They do when an entry is clicked.
        let list = e.role_name() == "combobox";
        if !list && e.set_value(value)? {
            return Ok(());
        }
        // A list to choose from: opens it, picks the entry, and closes it.
        let opened = e.expand(true);
        let entry = Target { name: Some(value.into()), ..Target::default() };
        let r = self.until(if list { 700 } else { 1500 }, |x| {
            let f = x.uia.find(e.window, &Target { role: Some("listitem".into()), ..entry.clone() })?;
            Ok(f.map(|f| f.0).filter(|i| i.name.trim().eq_ignore_ascii_case(value.trim()) || has(&i.name, value)))
        });
        let done = match &r {
            Ok(Some(i)) => match if list && opened { self.spot(i.clone())? } else { (i.clone(), None) } {
                (_, Some((x, y))) => {
                    self.send(&[Event::Move(x, y), Event::Button(Button::Left, true), Event::Button(Button::Left, false)])?;
                    return Ok(());
                }
                (i, None) => {
                    i.show();
                    i.select()
                }
            },
            // Some of them also take a text of their own.
            Ok(None) if list => e.set_value(value)?,
            _ => false,
        };
        if opened {
            e.expand(false);
        }
        r?;
        if done { Ok(()) } else { fail("failed", format!("\"{}\" has no choice \"{}\", and its value cannot be set.", short(&e.name), short(value))) }
    }
}

/// Frees what is not needed while nothing happens.
pub fn rest() {
    capture::tidy(Duration::from_secs(15));
}
