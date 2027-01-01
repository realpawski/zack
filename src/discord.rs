//! Voice calls in Discord: who is there, who speaks, and the own microphone and headset.
//!
//! The Discord app answers on a pipe on this computer. It lets a program in only under the name of
//! an application from Discord's developer portal, and the user has to agree once. Discord keeps
//! this door closed to applications of others unless it has approved them, so everybody uses an
//! own one. It needs no secret: the answer is tied to a random number that never leaves this file
//! in readable form (PKCE). The key Discord hands out is kept encrypted for this Windows user.

use crate::config;
use crate::engine::{MSG_NEWS, Notify};
use crate::http;
use crate::sys::event::Event;
use crate::sys::shell::{init_com, url_encode};
use crate::text::{t, wide};
use std::sync::{Arc, Mutex};
use windows::Data::Json::{JsonObject, JsonValue, JsonValueType};
use windows::Win32::Foundation::*;
use windows::Win32::Security::Cryptography::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::*;
use windows::core::{HSTRING, PCWSTR};

/// Both set at build time only, to try this without Discord.
const PIPE: &str = match option_env!("ZACK_DISCORD_PIPE") {
    Some(s) => s,
    None => r"\\.\pipe\discord-ipc-",
};
const KEYS: &str = match option_env!("ZACK_DISCORD_KEYS") {
    Some(s) => s,
    None => "https://discord.com/api/oauth2/token",
};
/// The page on which an application is created.
pub const PORTAL: &str = "https://discord.com/developers/applications";
/// Has to be entered there. Nothing is ever sent to it.
pub const REDIRECT: &str = "http://localhost";

/// Milliseconds between two looks whether Discord has been started.
const AGAIN: u32 = 20_000;
const SCOPES: &str = r#"["identify","rpc","rpc.voice.read","rpc.voice.write"]"#;

/// Whether this can be the number of an application, a user or a channel.
pub fn is_id(s: &str) -> bool {
    (15..=21).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Person {
    pub id: String,
    pub name: String,
    /// Address of the picture, or empty.
    pub face: String,
    pub mute: bool,
    pub deaf: bool,
    pub speaking: bool,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub enum Stage {
    /// Discord is not running.
    #[default]
    Absent,
    /// The user has not agreed yet.
    Ask,
    /// Discord is asking the user right now.
    Waiting,
    Ready,
    /// What went wrong, in the words of Discord.
    Trouble(String),
}

/// What there is to see.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Call {
    pub stage: Stage,
    /// The voice channel the user is in, or empty.
    pub channel: String,
    /// Empty for calls between friends.
    pub name: String,
    pub people: Vec<Person>,
    pub me: String,
    pub mute: bool,
    pub deaf: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Order {
    Connect,
    Mute(bool),
    Deafen(bool),
    Leave,
}

#[derive(Default)]
struct Shared {
    call: Mutex<Call>,
    orders: Mutex<Vec<Order>>,
}

/// Runs while it exists.
pub struct Discord {
    shared: Arc<Shared>,
    stop: Arc<Event>,
    wake: Arc<Event>,
}

impl Discord {
    /// Sends `MSG_NEWS` whenever the call has changed.
    pub fn start(id: &str, notify: Notify) -> Option<Discord> {
        let (stop, wake) = (Arc::new(Event::new(true)?), Arc::new(Event::new(false)?));
        let shared = Arc::new(Shared::default());
        let (id, s, end, look) = (id.to_owned(), shared.clone(), stop.clone(), wake.clone());
        std::thread::spawn(move || {
            init_com();
            run(&id, &s, notify, &end, &look)
        });
        Some(Discord { shared, stop, wake })
    }
    /// Made-up content for screenshots.
    pub fn demo(call: Call) -> Option<Discord> {
        let shared = Arc::new(Shared { call: Mutex::new(call), ..Default::default() });
        Some(Discord { shared, stop: Arc::new(Event::new(true)?), wake: Arc::new(Event::new(false)?) })
    }
    pub fn call(&self) -> Call {
        self.shared.call.lock().unwrap().clone()
    }
    pub fn order(&self, o: Order) {
        self.shared.orders.lock().unwrap().push(o);
        self.wake.set();
    }
    /// Somebody is looking, so find out at once whether Discord is there.
    pub fn look(&self) {
        self.wake.set();
    }
}
impl Drop for Discord {
    fn drop(&mut self) {
        self.stop.set();
    }
}

fn run(id: &str, s: &Shared, notify: Notify, stop: &Event, wake: &Event) {
    loop {
        let mut wait = AGAIN;
        if let Some(mut p) = Pipe::open() {
            let mut talk = Talk::new(id, Keys::load(id));
            match session(&mut p, &mut talk, s, notify, stop, wake) {
                End::Stop => return,
                // Trying the same again would only bring the same answer.
                End::Gone if matches!(talk.call.stage, Stage::Trouble(_)) => wait = u32::MAX,
                End::Gone => publish(s, notify, &Call::default()),
            }
        }
        if Event::first(&[stop, wake], wait) == Some(0) {
            return;
        }
    }
}

fn publish(s: &Shared, notify: Notify, call: &Call) {
    let mut c = s.call.lock().unwrap();
    if *c != *call {
        *c = call.clone();
        notify.send(MSG_NEWS);
    }
}

enum End {
    Stop,
    Gone,
}

fn session(p: &mut Pipe, talk: &mut Talk, s: &Shared, notify: Notify, stop: &Event, wake: &Event) -> End {
    let hello = format!(r#"{{"v":1,"client_id":"{}"}}"#, talk.id);
    if p.send(HELLO, &hello).is_err() {
        return End::Gone;
    }
    loop {
        for o in std::mem::take(&mut *s.orders.lock().unwrap()) {
            talk.order(o);
        }
        if let Some(need) = talk.need.take() {
            publish(s, notify, &talk.call);
            let keys = Keys::get(&talk.id, &need);
            talk.keys(&need, keys);
        }
        for m in std::mem::take(&mut talk.out) {
            if p.send(FRAME, &m).is_err() {
                return End::Gone;
            }
        }
        publish(s, notify, &talk.call);
        match p.wait(stop, wake) {
            Woken::Stop => return End::Stop,
            Woken::Order => {}
            Woken::Gone => return End::Gone,
            Woken::Data => {
                while let Some((op, text)) = match p.next() {
                    Ok(f) => f,
                    Err(()) => return End::Gone,
                } {
                    match op {
                        FRAME => talk.hear(&text),
                        PING => {
                            let _ = p.send(PONG, &text);
                        }
                        CLOSE => {
                            talk.closed(&text);
                            publish(s, notify, &talk.call);
                            return End::Gone;
                        }
                        _ => {}
                    }
                }
            }
        }
    }
}

// ---- what is said ----

enum Need {
    /// Turn this answer of Discord into keys.
    Trade { code: String, proof: String },
    /// The old key has expired.
    Renew(String),
}

/// One conversation with Discord, without the line it runs over.
struct Talk {
    id: String,
    keys: Option<Keys>,
    call: Call,
    out: Vec<String>,
    need: Option<Need>,
    /// Proves later on that the same program asks.
    proof: String,
    /// Whether the key was renewed already.
    renewed: bool,
    /// The channel whose events come in.
    followed: String,
    ready: bool,
    wanted: bool,
    count: u32,
}

fn quote(s: &str) -> String {
    JsonValue::CreateStringValue(&HSTRING::from(s)).and_then(|v| v.Stringify()).map_or("\"\"".into(), |s| s.to_string_lossy())
}
fn text(o: &JsonObject, name: &str) -> Option<String> {
    let v = o.GetNamedValue(&name.into()).ok()?;
    (v.ValueType().ok()? == JsonValueType::String).then(|| v.GetString().ok()).flatten().map(|s| s.to_string_lossy())
}
fn yes(o: &JsonObject, name: &str) -> Option<bool> {
    o.GetNamedBoolean(&name.into()).ok()
}
fn inner(o: &JsonObject, name: &str) -> Option<JsonObject> {
    o.GetNamedObject(&name.into()).ok()
}

/// Somebody in a voice channel, as Discord describes them.
fn person(o: &JsonObject) -> Option<Person> {
    let user = inner(o, "user")?;
    let id = text(&user, "id").filter(|i| is_id(i))?;
    let given = |o: &JsonObject, n: &str| text(o, n).filter(|s| !s.trim().is_empty());
    let name = given(o, "nick").or_else(|| given(&user, "global_name")).or_else(|| given(&user, "username")).unwrap_or_default();
    // This becomes part of an address, so it has to look like a checksum.
    let face = text(&user, "avatar").filter(|a| !a.is_empty() && a.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'));
    let face = face.map_or(String::new(), |a| format!("https://cdn.discordapp.com/avatars/{id}/{a}.png?size=128"));
    let state = inner(o, "voice_state");
    let any = |names: [&str; 2]| state.as_ref().is_some_and(|s| names.iter().any(|n| yes(s, n) == Some(true)));
    Some(Person { id, name, face, mute: any(["mute", "self_mute"]), deaf: any(["deaf", "self_deaf"]), speaking: false })
}

const IN_CHANNEL: [&str; 5] = ["VOICE_STATE_CREATE", "VOICE_STATE_UPDATE", "VOICE_STATE_DELETE", "SPEAKING_START", "SPEAKING_STOP"];

impl Talk {
    fn new(id: &str, keys: Option<Keys>) -> Talk {
        Talk {
            id: id.to_owned(),
            keys,
            call: Call::default(),
            out: vec![],
            need: None,
            proof: String::new(),
            renewed: false,
            followed: String::new(),
            ready: false,
            wanted: false,
            count: 0,
        }
    }

    fn say(&mut self, cmd: &str, evt: &str, args: &str) {
        self.count += 1;
        let evt = if evt.is_empty() { String::new() } else { format!(r#""evt":"{evt}","#) };
        self.out.push(format!(r#"{{"cmd":"{cmd}",{evt}"args":{args},"nonce":"zack-{}"}}"#, self.count));
    }

    fn order(&mut self, o: Order) {
        match o {
            Order::Connect if self.ready => self.authorize(),
            Order::Connect => self.wanted = true,
            _ if self.call.stage != Stage::Ready => {}
            Order::Mute(on) => self.say("SET_VOICE_SETTINGS", "", &format!(r#"{{"mute":{on}}}"#)),
            Order::Deafen(on) => self.say("SET_VOICE_SETTINGS", "", &format!(r#"{{"deaf":{on}}}"#)),
            Order::Leave => self.say("SELECT_VOICE_CHANNEL", "", r#"{"channel_id":null}"#),
        }
    }

    fn authorize(&mut self) {
        if matches!(self.call.stage, Stage::Waiting | Stage::Ready) {
            return;
        }
        let Some(proof) = random_text() else { return };
        let check = base64url(&sha256(proof.as_bytes()));
        self.proof = proof;
        self.call.stage = Stage::Waiting;
        let args = format!(r#"{{"client_id":"{}","scopes":{SCOPES},"code_challenge":"{check}","code_challenge_method":"S256"}}"#, self.id);
        self.say("AUTHORIZE", "", &args);
    }

    fn authenticate(&mut self) {
        let Some(k) = &self.keys else { return };
        let args = format!(r#"{{"access_token":{}}}"#, quote(&k.access));
        self.say("AUTHENTICATE", "", &args);
    }

    /// The answer to `need`.
    fn keys(&mut self, need: &Need, k: Result<Keys, Denied>) {
        match k {
            Ok(k) => {
                k.save(&self.id);
                self.keys = Some(k);
                self.authenticate();
            }
            // Then the user has to agree once more.
            Err(e) if e.for_good && matches!(need, Need::Renew(_)) => self.start_over(),
            Err(e) => self.call.stage = Stage::Trouble(e.why),
        }
    }
    fn start_over(&mut self) {
        Keys::forget();
        self.keys = None;
        self.call.stage = Stage::Ask;
    }

    /// Discord has hung up and said why.
    fn closed(&mut self, s: &str) {
        let why = JsonObject::Parse(&s.into()).ok().and_then(|o| text(&o, "message"));
        // Without a reason it was merely closed.
        if let Some(w) = why.filter(|w| !w.is_empty()) {
            self.call = Call { stage: Stage::Trouble(w), ..Default::default() };
        }
    }

    fn hear(&mut self, s: &str) {
        let Ok(o) = JsonObject::Parse(&s.into()) else { return };
        let (cmd, evt) = (text(&o, "cmd").unwrap_or_default(), text(&o, "evt").unwrap_or_default());
        let data = inner(&o, "data");
        if evt == "ERROR" {
            let why = data.as_ref().and_then(|d| text(d, "message")).unwrap_or_default();
            return self.refused(&cmd, why);
        }
        match (cmd.as_str(), evt.as_str()) {
            ("DISPATCH", "READY") => {
                self.ready = true;
                if self.keys.is_some() {
                    self.authenticate();
                } else {
                    self.call.stage = Stage::Ask;
                    if std::mem::take(&mut self.wanted) {
                        self.authorize();
                    }
                }
            }
            ("AUTHORIZE", _) => {
                let code = data.and_then(|d| text(&d, "code")).unwrap_or_default();
                self.need = Some(Need::Trade { code, proof: std::mem::take(&mut self.proof) });
            }
            ("AUTHENTICATE", _) => {
                self.call.stage = Stage::Ready;
                self.call.me = data.and_then(|d| text(&inner(&d, "user")?, "id")).unwrap_or_default();
                self.say("SUBSCRIBE", "VOICE_SETTINGS_UPDATE", "{}");
                self.say("SUBSCRIBE", "VOICE_CHANNEL_SELECT", "{}");
                self.say("GET_VOICE_SETTINGS", "", "{}");
                self.say("GET_SELECTED_VOICE_CHANNEL", "", "{}");
            }
            ("GET_VOICE_SETTINGS" | "SET_VOICE_SETTINGS", _) | ("DISPATCH", "VOICE_SETTINGS_UPDATE") => {
                let Some(d) = data else { return };
                self.call.mute = yes(&d, "mute").unwrap_or(self.call.mute);
                self.call.deaf = yes(&d, "deaf").unwrap_or(self.call.deaf);
            }
            ("DISPATCH", "VOICE_CHANNEL_SELECT") => match data.and_then(|d| text(&d, "channel_id")) {
                Some(_) => self.say("GET_SELECTED_VOICE_CHANNEL", "", "{}"),
                None => self.enter(None),
            },
            ("GET_SELECTED_VOICE_CHANNEL" | "SELECT_VOICE_CHANNEL", _) => self.enter(data),
            ("DISPATCH", "VOICE_STATE_CREATE" | "VOICE_STATE_UPDATE") => {
                if let Some(p) = data.and_then(|d| person(&d)) {
                    self.put(p);
                }
            }
            ("DISPATCH", "VOICE_STATE_DELETE") => {
                if let Some(p) = data.and_then(|d| person(&d)) {
                    self.call.people.retain(|x| x.id != p.id);
                }
            }
            ("DISPATCH", "SPEAKING_START" | "SPEAKING_STOP") => {
                let id = data.and_then(|d| text(&d, "user_id")).unwrap_or_default();
                if let Some(p) = self.call.people.iter_mut().find(|p| p.id == id) {
                    p.speaking = evt == "SPEAKING_START";
                }
            }
            _ => {}
        }
    }

    fn refused(&mut self, cmd: &str, why: String) {
        match cmd {
            "AUTHENTICATE" => match &self.keys {
                Some(k) if !self.renewed && !k.refresh.is_empty() => {
                    self.renewed = true;
                    self.need = Some(Need::Renew(k.refresh.clone()));
                }
                _ => self.start_over(),
            },
            "AUTHORIZE" => self.call.stage = Stage::Trouble(why),
            // Without these there is nothing to show.
            "GET_SELECTED_VOICE_CHANNEL" | "GET_VOICE_SETTINGS" => self.call.stage = Stage::Trouble(why),
            _ => {}
        }
    }

    fn put(&mut self, mut p: Person) {
        match self.call.people.iter_mut().find(|x| x.id == p.id) {
            Some(x) => {
                p.speaking = x.speaking;
                *x = p;
            }
            None => self.call.people.push(p),
        }
    }

    /// The channel the user is in now.
    fn enter(&mut self, channel: Option<JsonObject>) {
        let id = channel.as_ref().and_then(|c| text(c, "id")).filter(|i| is_id(i)).unwrap_or_default();
        let old = std::mem::take(&mut self.call.people);
        if let Some(c) = channel.filter(|_| !id.is_empty()) {
            self.call.name = text(&c, "name").unwrap_or_default();
            let list = c.GetNamedArray(&"voice_states".into()).ok();
            for i in 0..list.as_ref().and_then(|l| l.Size().ok()).unwrap_or(0) {
                if let Some(mut p) = list.as_ref().and_then(|l| person(&l.GetObjectAt(i).ok()?)) {
                    p.speaking = old.iter().any(|o| o.id == p.id && o.speaking);
                    self.put(p);
                }
            }
        } else {
            self.call.name.clear();
        }
        self.call.channel = id.clone();
        if self.followed == id {
            return;
        }
        let before = std::mem::replace(&mut self.followed, id.clone());
        for (cmd, channel) in [("UNSUBSCRIBE", &before), ("SUBSCRIBE", &id)] {
            if !channel.is_empty() {
                IN_CHANNEL.iter().for_each(|e| self.say(cmd, e, &format!(r#"{{"channel_id":"{channel}"}}"#)));
            }
        }
        if !id.is_empty() {
            // Somebody may have come or gone before the events began.
            self.say("GET_SELECTED_VOICE_CHANNEL", "", "{}");
        }
    }
}

// ---- keys ----

#[derive(Clone, PartialEq, Debug)]
struct Keys {
    access: String,
    refresh: String,
}

struct Denied {
    why: String,
    /// Said by Discord, and not by a network that is down.
    for_good: bool,
}

fn key_file() -> std::path::PathBuf {
    config::data_dir().join("discord.key")
}

impl Keys {
    /// `None` when there are none for this application.
    fn load(id: &str) -> Option<Keys> {
        let s = String::from_utf8(protect(&std::fs::read(key_file()).ok()?, false)?).ok()?;
        let mut l = s.lines();
        let (of, access, refresh) = (l.next()?, l.next()?, l.next().unwrap_or(""));
        (of == id).then(|| Keys { access: access.into(), refresh: refresh.into() })
    }
    fn save(&self, id: &str) {
        if let Some(b) = protect(format!("{id}\n{}\n{}", self.access, self.refresh).as_bytes(), true) {
            let _ = std::fs::write(key_file(), b);
        }
    }
    fn forget() {
        let _ = std::fs::remove_file(key_file());
    }

    fn get(id: &str, need: &Need) -> Result<Keys, Denied> {
        let form = match need {
            Need::Trade { code, proof } => format!(
                "grant_type=authorization_code&client_id={id}&code={}&redirect_uri={}&code_verifier={proof}",
                url_encode(code),
                url_encode(REDIRECT)
            ),
            Need::Renew(r) => format!("grant_type=refresh_token&client_id={id}&refresh_token={}", url_encode(r)),
        };
        let r = http::post(KEYS, &form).map_err(|e| Denied { why: e.to_string(), for_good: false })?;
        let o = JsonObject::Parse(&HSTRING::from(String::from_utf8_lossy(&r.body).as_ref())).ok();
        let get = |n: &str| o.as_ref().and_then(|o| text(o, n)).filter(|s| !s.is_empty());
        match get("access_token") {
            Some(access) => Ok(Keys { access, refresh: get("refresh_token").unwrap_or_default() }),
            None => Err(Denied {
                why: get("error_description").or_else(|| get("error")).unwrap_or_else(|| format!("HTTP {}", r.status)),
                for_good: (400..500).contains(&r.status) && r.status != 429,
            }),
        }
    }
}

/// Cuts the connection for good.
pub fn forget() {
    Keys::forget();
}

/// Encrypts something so that only this Windows user can read it, or the opposite.
fn protect(data: &[u8], on: bool) -> Option<Vec<u8>> {
    let from = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut to = CRYPT_INTEGER_BLOB::default();
    // SAFETY: the input is only read; the output is copied and freed.
    unsafe {
        if on {
            CryptProtectData(&from, PCWSTR::null(), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut to).ok()?;
        } else {
            CryptUnprotectData(&from, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut to).ok()?;
        }
        let v = std::slice::from_raw_parts(to.pbData, to.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(to.pbData as *mut _)));
        Some(v)
    }
}

fn sha256(data: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    // SAFETY: both buffers are passed with their length.
    unsafe {
        let _ = BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out);
    }
    out
}

fn base64url(data: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut s = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        (0..=c.len()).for_each(|i| s.push(ABC[(n >> (18 - 6 * i) & 63) as usize] as char));
    }
    s
}

/// 43 letters nobody can guess.
fn random_text() -> Option<String> {
    let mut b = [0u8; 32];
    // SAFETY: fills our buffer.
    unsafe { BCryptGenRandom(None, &mut b, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }.ok().ok()?;
    Some(base64url(&b))
}

// ---- the line ----

const HELLO: u32 = 0;
const FRAME: u32 = 1;
const CLOSE: u32 = 2;
const PING: u32 = 3;
const PONG: u32 = 4;
/// Nothing Discord says is longer.
const LONGEST: usize = 4 << 20;

enum Woken {
    Stop,
    Order,
    Data,
    Gone,
}

struct Pipe {
    file: HANDLE,
    /// Windows writes into these two while a read is under way, so they must not move.
    job: Box<OVERLAPPED>,
    part: Box<[u8; 16384]>,
    reading: bool,
    came: Event,
    sent: Event,
    data: Vec<u8>,
}

impl Pipe {
    fn open() -> Option<Pipe> {
        let (came, sent) = (Event::new(true)?, Event::new(true)?);
        let file = (0..10).find_map(|i| {
            let name = wide(&format!("{PIPE}{i}"));
            let access = (GENERIC_READ | GENERIC_WRITE).0;
            // Whoever is at the other end must not act in the name of the user.
            let flags = FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION;
            // SAFETY: NUL-terminated name; the handle is closed in `drop`.
            unsafe { CreateFileW(PCWSTR(name.as_ptr()), access, FILE_SHARE_NONE, None, OPEN_EXISTING, flags, None) }.ok()
        })?;
        Some(Pipe { file, job: Box::default(), part: Box::new([0; 16384]), reading: false, came, sent, data: vec![] })
    }

    fn send(&self, op: u32, text: &str) -> Result<(), ()> {
        let mut b = [op.to_le_bytes(), (text.len() as u32).to_le_bytes()].concat();
        b.extend_from_slice(text.as_bytes());
        let mut job = OVERLAPPED { hEvent: self.sent.handle(), ..Default::default() };
        let mut n = 0;
        // SAFETY: buffer and job live until the write is over, which is waited for.
        unsafe {
            if let Err(e) = WriteFile(self.file, Some(&b), None, Some(&mut job))
                && e.code() != ERROR_IO_PENDING.to_hresult()
            {
                return Err(());
            }
            // Discord may hang; then the line is given up.
            if Event::first(&[&self.sent], 5000).is_none() {
                let _ = CancelIoEx(self.file, Some(&job));
            }
            GetOverlappedResult(self.file, &job, &mut n, true).map_err(|_| ())?;
        }
        if n as usize == b.len() { Ok(()) } else { Err(()) }
    }

    fn wait(&mut self, stop: &Event, wake: &Event) -> Woken {
        if !self.reading {
            *self.job = OVERLAPPED { hEvent: self.came.handle(), ..Default::default() };
            // SAFETY: both boxes stay where they are until the read is over, see `drop`.
            if let Err(e) = unsafe { ReadFile(self.file, Some(&mut self.part[..]), None, Some(&mut *self.job)) }
                && e.code() != ERROR_IO_PENDING.to_hresult()
            {
                return Woken::Gone;
            }
            self.reading = true;
        }
        match Event::first(&[stop, wake, &self.came], u32::MAX) {
            Some(1) => Woken::Order,
            Some(2) => {
                self.reading = false;
                let mut n = 0;
                // SAFETY: the read is over.
                if unsafe { GetOverlappedResult(self.file, &*self.job, &mut n, false) }.is_err() || n == 0 {
                    return Woken::Gone;
                }
                self.data.extend_from_slice(&self.part[..n as usize]);
                Woken::Data
            }
            _ => Woken::Stop,
        }
    }

    /// The next complete message. An error means that the other end talks nonsense.
    fn next(&mut self) -> Result<Option<(u32, String)>, ()> {
        next_frame(&mut self.data)
    }
}

fn next_frame(data: &mut Vec<u8>) -> Result<Option<(u32, String)>, ()> {
    let number = |at: usize| data.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let (Some(op), Some(len)) = (number(0), number(4)) else { return Ok(None) };
    let end = 8 + len as usize;
    if len as usize > LONGEST {
        return Err(());
    }
    let Some(body) = data.get(8..end) else { return Ok(None) };
    let s = String::from_utf8_lossy(body).into_owned();
    data.drain(..end);
    Ok(Some((op, s)))
}

impl Drop for Pipe {
    fn drop(&mut self) {
        // SAFETY: the read has to be over before its buffers go away.
        unsafe {
            if self.reading {
                let _ = CancelIoEx(self.file, Some(&*self.job));
                let _ = GetOverlappedResult(self.file, &*self.job, &mut 0, true);
            }
            let _ = CloseHandle(self.file);
        }
    }
}

/// What a call is called: its channel, or the others in it.
pub fn title(c: &Call) -> String {
    if !c.name.is_empty() {
        return c.name.clone();
    }
    let others: Vec<&str> = c.people.iter().filter(|p| p.id != c.me).map(|p| p.name.as_str()).collect();
    if others.is_empty() { t("Call").to_owned() } else { others.join(", ") }
}

#[cfg(test)]
mod tests {
    use super::*;
    const ME: &str = "190320984123768832";
    const MIA: &str = "190320984123768833";
    const ROOM: &str = "199737254929760257";

    fn who(id: &str, nick: &str, mute: bool) -> String {
        format!(
            r#"{{"nick":"{nick}","mute":false,"voice_state":{{"mute":false,"self_mute":{mute},"deaf":false,"self_deaf":false}},
            "user":{{"id":"{id}","username":"user","avatar":"b004ec17","bot":false}}}}"#
        )
    }
    fn dispatch(evt: &str, data: &str) -> String {
        format!(r#"{{"cmd":"DISPATCH","evt":"{evt}","data":{data}}}"#)
    }
    fn said(k: &mut Talk) -> Vec<String> {
        let name = |s: &String| {
            let o = JsonObject::Parse(&s.as_str().into()).unwrap();
            format!("{} {}", text(&o, "cmd").unwrap(), text(&o, "evt").unwrap_or_default()).trim().to_owned()
        };
        std::mem::take(&mut k.out).iter().map(name).collect()
    }
    fn in_call() -> Talk {
        let mut k = Talk::new("1", Some(Keys { access: "a\"b".into(), refresh: "r".into() }));
        k.hear(&dispatch("READY", "{}"));
        assert_eq!(said(&mut k), ["AUTHENTICATE"]);
        k.hear(&format!(r#"{{"cmd":"AUTHENTICATE","evt":null,"data":{{"user":{{"id":"{ME}"}}}}}}"#));
        assert_eq!(k.call.stage, Stage::Ready);
        said(&mut k);
        let room = format!(
            r#"{{"cmd":"GET_SELECTED_VOICE_CHANNEL","data":{{"id":"{ROOM}","name":"General","voice_states":[{},{}]}}}}"#,
            who(ME, "Me", false),
            who(MIA, "Mia", true)
        );
        k.hear(&room);
        // The events begin, and then it asks once more.
        assert_eq!(said(&mut k).iter().filter(|s| s.starts_with("SUBSCRIBE")).count(), IN_CHANNEL.len());
        k.hear(&room);
        assert!(k.out.is_empty());
        k
    }

    #[test]
    fn follows_a_call() {
        let mut k = in_call();
        assert_eq!((title(&k.call).as_str(), k.call.people.len()), ("General", 2));
        assert_eq!((k.call.people[1].name.as_str(), k.call.people[1].mute), ("Mia", true));
        assert_eq!(k.call.people[1].face, format!("https://cdn.discordapp.com/avatars/{MIA}/b004ec17.png?size=128"));
        k.hear(&dispatch("SPEAKING_START", &format!(r#"{{"user_id":"{MIA}"}}"#)));
        k.hear(&dispatch("VOICE_STATE_UPDATE", &who(MIA, "Mia", false)));
        assert_eq!((k.call.people[1].speaking, k.call.people[1].mute), (true, false));
        k.hear(&dispatch("SPEAKING_STOP", &format!(r#"{{"user_id":"{MIA}"}}"#)));
        assert!(!k.call.people[1].speaking);
        k.hear(&dispatch("VOICE_STATE_DELETE", &who(MIA, "Mia", false)));
        assert_eq!(k.call.people.len(), 1);
        k.hear(&dispatch("VOICE_CHANNEL_SELECT", r#"{"channel_id":null,"guild_id":null}"#));
        assert!(k.call.channel.is_empty() && k.call.people.is_empty());
        assert_eq!(said(&mut k).iter().filter(|s| s.starts_with("UNSUBSCRIBE")).count(), IN_CHANNEL.len());
    }

    #[test]
    fn microphone_and_headset() {
        let mut k = in_call();
        k.order(Order::Mute(true));
        assert!(k.out[0].contains(r#""args":{"mute":true}"#));
        assert!(!k.call.mute); // not before Discord says so
        k.hear(&dispatch("VOICE_SETTINGS_UPDATE", r#"{"mute":true,"deaf":false}"#));
        assert!(k.call.mute && !k.call.deaf);
    }

    #[test]
    fn asks_once_and_renews_the_key() {
        let mut k = Talk::new("1", None);
        k.order(Order::Connect);
        assert!(k.out.is_empty()); // too early
        k.hear(&dispatch("READY", "{}"));
        assert_eq!(k.call.stage, Stage::Waiting);
        assert_eq!(said(&mut k), ["AUTHORIZE"]);
        k.hear(r#"{"cmd":"AUTHORIZE","data":{"code":"xyz"}}"#);
        assert!(matches!(&k.need, Some(Need::Trade { code, proof }) if code == "xyz" && proof.len() == 43));

        let mut k = Talk::new("1", Some(Keys { access: "old".into(), refresh: "r".into() }));
        k.hear(&dispatch("READY", "{}"));
        k.hear(r#"{"cmd":"AUTHENTICATE","evt":"ERROR","data":{"code":4009,"message":"Invalid token"}}"#);
        assert!(matches!(&k.need, Some(Need::Renew(r)) if r == "r"));
        // Without a network the old key may still be good tomorrow.
        k.keys(&Need::Renew("r".into()), Err(Denied { why: "offline".into(), for_good: false }));
        assert_eq!((&k.call.stage, k.keys.is_some()), (&Stage::Trouble("offline".into()), true));
    }

    #[test]
    fn says_why_discord_refuses() {
        let mut k = Talk::new("1", None);
        k.closed(r#"{"code":4000,"message":"Invalid Client ID"}"#);
        assert_eq!(k.call.stage, Stage::Trouble("Invalid Client ID".into()));
        k.hear("no json");
        k.hear(r#"{"cmd":"GET_SELECTED_VOICE_CHANNEL","data":null}"#);
    }

    #[test]
    fn messages_in_pieces() {
        let mut d = vec![1, 0, 0, 0, 2, 0, 0, 0, b'{'];
        assert_eq!(next_frame(&mut d), Ok(None));
        d.extend_from_slice(&[b'}', 3, 0]);
        assert_eq!(next_frame(&mut d), Ok(Some((1, "{}".into()))));
        assert_eq!((next_frame(&mut d), d.len()), (Ok(None), 2));
        assert_eq!(next_frame(&mut vec![255; 8]), Err(()));
    }

    #[test]
    fn keys_are_encrypted() {
        let b = protect(b"secret", true).unwrap();
        assert!(!b.windows(6).any(|w| w == b"secret"));
        assert_eq!(protect(&b, false).unwrap(), b"secret");
        assert_eq!(protect(b"nonsense", false), None);
        // The example in RFC 7636.
        let check = base64url(&sha256(b"dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"));
        assert_eq!(check, "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        assert_eq!(random_text().map(|s| s.len()), Some(43));
    }

    #[test]
    fn numbers_of_applications() {
        assert!(is_id("192741864418312192"));
        assert!(!is_id("") && !is_id("19274186441831219x") && !is_id("1234"));
    }
}
