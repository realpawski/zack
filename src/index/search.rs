//! Substring search over all names, split across cores.

use super::classify::*;
use super::live::Index;
use memchr::memmem::Finder;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Filter {
    #[default]
    All,
    Files,
    Folders,
    Pictures,
    Videos,
    Music,
    Documents,
}

impl Filter {
    pub const ALL: [Filter; 7] =
        [Filter::All, Filter::Files, Filter::Folders, Filter::Pictures, Filter::Videos, Filter::Music, Filter::Documents];
    fn accepts(self, k: Kind) -> bool {
        match self {
            Filter::All => k != Kind::StartMenuLink,
            Filter::Files => !matches!(k, Kind::Folder | Kind::StartMenuLink),
            Filter::Folders => k == Kind::Folder,
            Filter::Pictures => k == Kind::Picture,
            Filter::Videos => k == Kind::Video,
            Filter::Music => k == Kind::Music,
            Filter::Documents => k == Kind::Document,
        }
    }
}

pub struct Hits {
    /// Best entries first.
    pub ids: Vec<u32>,
    pub total: usize,
}

struct Query<'a> {
    terms: Vec<Vec<u8>>,
    finders: Vec<Finder<'a>>,
    filter: Filter,
    limit: usize,
}

#[derive(Default)]
struct Best {
    items: Vec<(u32, u32)>, // (score, id)
    cut: Option<u32>,
    total: usize,
}

impl Best {
    fn push(&mut self, score: u32, id: u32, limit: usize) {
        self.total += 1;
        if self.cut.is_some_and(|c| score >= c) {
            return;
        }
        self.items.push((score, id));
        if self.items.len() >= limit * 4 {
            self.items.select_nth_unstable(limit);
            self.items.truncate(limit);
            self.cut = self.items.iter().map(|x| x.0).max();
        }
    }
}

pub fn terms_of(text: &str) -> Vec<Vec<u8>> {
    let mut t: Vec<Vec<u8>> = text
        .split_whitespace()
        .map(|w| {
            let mut v = Vec::new();
            fold_into(w.trim_start_matches('*'), &mut v);
            v.retain(|&b| b != 0);
            v
        })
        .filter(|v| !v.is_empty())
        .collect();
    t.sort_by_key(|v| std::cmp::Reverse(v.len()));
    t.dedup();
    t.truncate(6);
    t
}

/// Lower is better.
fn score(name: &[u8], at: usize, term: &[u8], kind: Kind, penalty: u8) -> u32 {
    let stem = if kind == Kind::Folder { name.len() } else { memchr::memrchr(b'.', name).filter(|&d| d > 0).unwrap_or(name.len()) };
    let place = if at == 0 && (term.len() == stem || term.len() == name.len()) {
        0
    } else if at == 0 {
        12
    } else if !name[at - 1].is_ascii_alphanumeric() && name[at - 1] < 0x80 {
        22
    } else {
        44
    };
    let kind = match kind {
        Kind::Folder | Kind::App => 0,
        Kind::File | Kind::Code => 8,
        _ => 3,
    };
    (place + kind + penalty as u32) * 64 + (name.len() as u32).min(255) / 4
}

impl Index {
    pub fn search(&self, text: &str, filter: Filter, limit: usize) -> Hits {
        let terms = terms_of(text);
        if terms.is_empty() {
            return Hits { ids: Vec::new(), total: 0 };
        }
        let finders = terms.iter().map(|t| Finder::new(t).into_owned()).collect();
        let q = Query { terms, finders, filter, limit };

        let n = self.base.len;
        let cores = std::thread::available_parallelism().map_or(4, |c| c.get());
        let threads = if n < 100_000 { 1 } else { cores.min(8) };
        let step = n.div_ceil(threads).max(1);
        let mut parts: Vec<Best> = std::thread::scope(|s| {
            let hs: Vec<_> = (0..threads)
                .map(|t| {
                    let q = &q;
                    s.spawn(move || self.search_range(q, t * step, ((t + 1) * step).min(n)))
                })
                .collect();
            hs.into_iter().map(|h| h.join().unwrap_or_default()).collect()
        });

        let mut extra = Best::default();
        for (k, e) in self.added.iter().enumerate().filter(|(_, e)| e.alive) {
            let id = (n + k) as u32;
            for a in 0..q.terms.len() {
                if let Some(at) = q.finders[a].find(&e.folded) {
                    self.consider(&q, a, id, &e.folded, at, &mut extra);
                }
            }
        }
        parts.push(extra);

        let total = parts.iter().map(|p| p.total).sum();
        let mut all: Vec<(u32, u32)> = parts.into_iter().flat_map(|p| p.items).collect();
        all.sort_unstable();
        all.truncate(limit);
        Hits { ids: all.into_iter().map(|x| x.1).collect(), total }
    }

    fn search_range(&self, q: &Query, from: usize, to: usize) -> Best {
        let mut best = Best::default();
        if from >= to {
            return best;
        }
        let off = self.base.name_off();
        let start = off[from] as usize;
        let hay = &self.base.names()[start..off[to] as usize];
        for a in 0..q.terms.len() {
            let term = q.terms[a].len();
            let mut pos = 0;
            let mut i = from;
            while let Some(p) = hay.get(pos..).and_then(|h| q.finders[a].find(h)) {
                let hit = start + pos + p;
                i = entry_at(off, i, to, hit);
                let (b, e) = (off[i] as usize, off[i + 1] as usize);
                if hit + term < e {
                    let name = &hay[b - start..e - 1 - start];
                    self.consider(q, a, i as u32, name, hit - b, &mut best);
                }
                pos = e - start;
                i += 1;
                if i >= to {
                    break;
                }
            }
        }
        best
    }

    /// `anchor` matched inside `name`; the other words may match the name or any folder above it.
    fn consider(&self, q: &Query, anchor: usize, id: u32, name: &[u8], at: usize, best: &mut Best) {
        let kind = self.kind(id);
        if !q.filter.accepts(kind) {
            return;
        }
        let mut missing: u32 = 0;
        for (t, f) in q.finders.iter().enumerate() {
            if t != anchor && f.find(name).is_none() {
                missing |= 1 << t;
            } else if t < anchor {
                return; // already counted when that earlier word was the anchor
            }
        }
        if !self.dead.is_empty() && self.dead.contains(&id) {
            return;
        }
        let penalty = self.penalty(id);
        let mut extra = 0;
        if missing != 0 {
            extra = 8;
            let (mut p, mut guard) = (self.parent(id), 0);
            while missing != 0 && p != super::base::NONE && guard < 200 {
                let folder = self.extra(p).map_or_else(|| self.base.folded(p), |e| &e.folded);
                for (t, f) in q.finders.iter().enumerate() {
                    if missing & (1 << t) != 0 && f.find(folder).is_some() {
                        missing &= !(1 << t);
                    }
                }
                p = self.parent(p);
                guard += 1;
            }
            if missing != 0 {
                return;
            }
        }
        best.push(score(name, at, &q.terms[anchor], kind, penalty) + extra * 64, id, q.limit);
    }
}

/// Finds the entry whose name contains byte `hit`, galloping forward from `i`.
fn entry_at(off: &[u32], i: usize, to: usize, hit: usize) -> usize {
    let hit = hit as u32;
    let (mut lo, mut step) = (i, 1);
    while lo + step < to && off[lo + step] <= hit {
        lo += step;
        step *= 2;
    }
    let hi = (lo + step).min(to);
    lo + off[lo + 1..=hi].partition_point(|&o| o <= hit).min(hi - lo - 1)
}
