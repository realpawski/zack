//! Lyrics that follow the music, from the free database at lrclib.net.
//!
//! Only asked when the user has switched lyrics on. The question carries title, artist and
//! length of the song and nothing else; answers are kept in memory until Zack ends.

use crate::engine::{MSG_NEWS, Notify};
use crate::http::get;
use crate::sys::shell::url_encode;
use std::sync::{Arc, Mutex};
use windows::Data::Json::{JsonArray, JsonObject, JsonValueType};
use windows::core::{HSTRING, h};

const API: &str = "https://lrclib.net/api";
/// Songs to remember.
const KEEP: usize = 30;
/// Seconds; whatever is longer is not a song.
const LONGEST: f64 = 1200.0;

/// When a line begins, in seconds, and what is sung.
pub type Line = (f64, String);

#[derive(Clone, PartialEq, Debug)]
pub enum Found {
    Looking,
    Nothing,
    /// No answer; the next look asks again.
    Offline,
    Lines(Arc<Vec<Line>>),
}

pub struct Lyrics {
    songs: Arc<Mutex<Vec<(String, Found)>>>,
    notify: Notify,
}

fn key(title: &str, artist: &str) -> String {
    format!("{title}\0{artist}")
}

impl Lyrics {
    pub fn new(notify: Notify) -> Lyrics {
        Lyrics { songs: Arc::default(), notify }
    }

    pub fn of(&self, title: &str, artist: &str) -> Option<Found> {
        let k = key(title, artist);
        self.songs.lock().unwrap().iter().find(|s| s.0 == k).map(|s| s.1.clone())
    }

    /// Looks a song up in the background, unless it is known already.
    pub fn want(&self, title: &str, artist: &str, length: f64) {
        // Films and long mixes are nobody's business.
        if title.is_empty() || length > LONGEST {
            return self.put(&key(title, artist), Found::Nothing);
        }
        if self.of(title, artist).is_some_and(|f| f != Found::Offline) {
            return;
        }
        let k = key(title, artist);
        self.put(&k, Found::Looking);
        let (songs, notify) = (self.songs.clone(), self.notify);
        let (title, artist) = (title.to_owned(), artist.to_owned());
        std::thread::spawn(move || {
            let f = look_up(&title, &artist, length);
            put(&songs, &k, f);
            notify.send(MSG_NEWS);
        });
    }

    /// Made-up content for screenshots.
    pub fn demo(&self, title: &str, artist: &str, lines: Vec<Line>) {
        self.put(&key(title, artist), Found::Lines(Arc::new(lines)));
    }
    fn put(&self, k: &str, f: Found) {
        put(&self.songs, k, f);
    }
}

fn put(songs: &Mutex<Vec<(String, Found)>>, k: &str, f: Found) {
    let mut s = songs.lock().unwrap();
    s.retain(|x| x.0 != k);
    s.push((k.to_owned(), f));
    let over = s.len().saturating_sub(KEEP);
    s.drain(..over);
}

fn look_up(title: &str, artist: &str, length: f64) -> Found {
    let mut offline = false;
    let mut ask = |url: String| match get(&url, true, 4 << 20, &mut |_| ()) {
        Ok(r) => String::from_utf8(r.body).ok(),
        Err(e) => {
            // "HTTP 404" is an answer, everything else is trouble on the way.
            offline |= !e.to_string().starts_with("HTTP 4");
            None
        }
    };
    let field = |name: &str, s: &str| format!("{name}={}", url_encode(s));
    if !artist.is_empty() {
        let long = if length > 0.0 { format!("&duration={}", length.round()) } else { String::new() };
        let url = format!("{API}/get?{}&{}{long}", field("artist_name", artist), field("track_name", title));
        if let Some(l) = ask(url).and_then(|s| JsonObject::Parse(&s.into()).ok()).and_then(|o| lines_of(&o)) {
            return Found::Lines(Arc::new(l));
        }
    }
    // Browsers name the channel as artist and put everything else into the title.
    let (track, artist) = tidy(title, artist);
    let url = format!("{API}/search?{}&{}", field("track_name", &track), field("artist_name", &artist));
    let best = ask(url).and_then(|s| JsonArray::Parse(&s.into()).ok()).and_then(|a| {
        let songs = (0..a.Size().unwrap_or(0)).filter_map(|i| {
            let o = a.GetObjectAt(i).ok()?;
            let off = if length > 0.0 { (o.GetNamedNumber(h!("duration")).ok()? - length).abs() } else { 0.0 };
            // Another length means another recording, and its lines would come at the wrong time.
            if off > 4.0 { None } else { Some((off, lines_of(&o)?)) }
        });
        songs.min_by(|a, b| a.0.total_cmp(&b.0))
    });
    match best {
        Some((_, l)) => Found::Lines(Arc::new(l)),
        None if offline => Found::Offline,
        None => Found::Nothing,
    }
}

fn lines_of(o: &JsonObject) -> Option<Vec<Line>> {
    let name: &HSTRING = h!("syncedLyrics");
    if o.GetNamedValue(name).ok()?.ValueType().ok()? != JsonValueType::String {
        return None;
    }
    Some(parse(&o.GetNamedString(name).ok()?.to_string_lossy())).filter(|l| !l.is_empty())
}

/// "Artist - Song (Official Video)" by "ArtistVEVO" -> ("Song", "Artist")
fn tidy(title: &str, artist: &str) -> (String, String) {
    const EXTRA: [&str; 9] = ["official", "video", "audio", "lyric", "visuali", "remaster", "feat", "ft.", "prod"];
    let mut t = String::new();
    let mut rest = title;
    while let Some(from) = rest.find(['(', '[']) {
        let close = if rest.as_bytes()[from] == b'(' { ')' } else { ']' };
        let Some(to) = rest[from..].find(close).map(|n| from + n + 1) else { break };
        let inside = rest[from..to].to_lowercase();
        t += if EXTRA.iter().any(|e| inside.contains(e)) { rest[..from].trim_end() } else { &rest[..to] };
        rest = &rest[to..];
    }
    t += rest;
    let artist = artist.trim_end_matches(" - Topic").trim_end_matches("VEVO").trim();
    match t.split_once(" - ") {
        Some((a, s)) => (s.trim().to_owned(), a.trim().to_owned()),
        None => (t.trim().to_owned(), artist.to_owned()),
    }
}

/// Reads "[01:02.34] text" lines; one text may have several times.
pub fn parse(s: &str) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    for mut l in s.lines().map(str::trim) {
        let mut times = Vec::new();
        while let Some((stamp, rest)) = l.strip_prefix('[').and_then(|l| l.split_once(']')) {
            let time = stamp.split_once(':').and_then(|(m, s)| Some(m.parse::<u32>().ok()? as f64 * 60.0 + s.parse::<f64>().ok()?));
            let Some(time) = time.filter(|t| t.is_finite() && *t >= 0.0) else { break };
            times.push(time);
            l = rest.trim_start();
        }
        out.extend(times.into_iter().map(|t| (t, l.to_owned())));
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

/// Index of the line that is sung at `at`, or `None` before the first one.
pub fn line_at(lines: &[Line], at: f64) -> Option<usize> {
    lines.partition_point(|l| l.0 <= at).checked_sub(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn times() {
        let l = parse("[ar: Somebody]\n[00:12.50] one\n[01:02.00][00:20.25]two\n[00:30.00]\nno time\n[xx:yy] bad");
        let texts: Vec<_> = l.iter().map(|l| (l.0, l.1.as_str())).collect();
        assert_eq!(texts, [(12.5, "one"), (20.25, "two"), (30.0, ""), (62.0, "two")]);
        assert_eq!((line_at(&l, 3.0), line_at(&l, 12.5), line_at(&l, 29.0), line_at(&l, 900.0)), (None, Some(0), Some(1), Some(3)));
    }
    #[test]
    fn browser_titles() {
        let both = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        assert_eq!(tidy("Some One - A Song (Official Video)", "SomeOneVEVO"), both("A Song", "Some One"));
        assert_eq!(tidy("A Song [Lyrics] (Live)", "Some One - Topic"), both("A Song (Live)", "Some One"));
        assert_eq!(tidy("Broken (Official", "X"), both("Broken (Official", "X"));
    }
    #[test]
    fn answers() {
        let o = |s: &str| lines_of(&JsonObject::Parse(&s.into()).unwrap());
        assert_eq!(o(r#"{"syncedLyrics":"[00:01.00] h\u00e9"}"#), Some(vec![(1.0, "hé".into())]));
        assert_eq!(o(r#"{"syncedLyrics":null}"#), None);
        assert_eq!(o(r#"{"plainLyrics":"x"}"#), None);
    }
}
