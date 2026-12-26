// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Spell check in the message, reply and edit boxes. The checker is the computer's own (macOS `NSSpellChecker`, Windows
//! `ISpellChecker`, Linux: the installed Hunspell dictionaries), so no text ever leaves the machine. Words are checked only when the
//! box's layout changes, and each word once (bounded cache): a frame with nothing new costs one pointer comparison per box.

use eframe::egui::{self, Stroke, text::CCursor, text::LayoutJob, text_edit::TextEditOutput};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::sync::{Arc, mpsc};

/// What a platform checker does. All called on the UI thread.
pub trait Checker {
    fn correct(&self, word: &str) -> bool;
    /// The answer may come later, from another thread (which then wakes the window). Nobody waits for it once the receiver is dropped.
    fn suggest(&self, word: &str, ctx: &egui::Context) -> mpsc::Receiver<Vec<String>>;
    /// "Add to dictionary".
    fn learn(&self, word: &str);
}

const MAX_TEXT: usize = 20_000; // characters. shortcut: a longer draft is not checked; a post holds at most 16 383
const MAX_WORD: usize = 40;
const MAX_CACHED: usize = 8_000; // more than a draft of `MAX_TEXT` can hold (6 667), so typing in one does not ask again
const PER_FRAME: usize = 100; // new words asked of the checker in one frame (about 7 ms on macOS); the rest follow on the next
const MAX_MARKS: usize = 100;

thread_local! {
    static ENABLED: Cell<bool> = const { Cell::new(false) };
    static STATE: RefCell<State> = RefCell::default();
}

/// Mirrors the setting for the drawing code (see `settings::set_view`).
pub fn set_enabled(on: bool) {
    ENABLED.set(on);
}

#[derive(Default)]
struct State {
    /// `None`: not opened yet. `Some(None)`: this computer has no checker.
    checker: Option<Option<Rc<dyn Checker>>>,
    words: HashMap<String, bool>,
    ignored: HashSet<String>,
    boxes: HashMap<egui::Id, Marks>,
    /// The word the suggestion list is for.
    target: Option<Target>,
}

struct Marks {
    /// The layout the marks were made for (the same `Arc` as long as text, width and font are unchanged).
    job: Arc<LayoutJob>,
    misses: Vec<Miss>,
    /// Words checked so far, while some are left for the next frames. The check goes on from there: it ends whatever the cache still holds.
    pending: Option<usize>,
}

struct Miss {
    /// In characters of the text.
    range: Range<usize>,
    word: String,
    /// The underline, from the galley's origin.
    line: [egui::Pos2; 2],
}

#[derive(Clone)]
struct Target {
    id: egui::Id,
    range: Range<usize>,
    word: String,
    suggestions: Vec<String>,
    /// Where the suggestions will come from, until they are here. A newer target (or none, after a sign-out) drops it, and a late answer with it.
    waiting: Option<Rc<mpsc::Receiver<Vec<String>>>>,
}

impl Target {
    fn poll(&mut self) {
        match self.waiting.as_ref().map(|w| w.try_recv()) {
            None | Some(Err(mpsc::TryRecvError::Empty)) => {}
            Some(answer) => (self.suggestions, self.waiting) = (answer.unwrap_or_default(), None), // (an error: the job was refused or died)
        }
    }
}

/// An answer that is there at once.
#[cfg(any(windows, target_os = "macos", test))]
fn ready(found: Vec<String>) -> mpsc::Receiver<Vec<String>> {
    let (tx, rx) = mpsc::channel();
    let _ = tx.send(found);
    rx
}

impl State {
    fn checker(&mut self) -> Option<Rc<dyn Checker>> {
        self.checker.get_or_insert_with(open).clone()
    }

    /// Cached verdict; `None` when this frame's budget is spent.
    fn correct(&mut self, checker: &dyn Checker, word: &str, budget: &mut usize) -> Option<bool> {
        if self.ignored.contains(word) {
            return Some(true);
        }
        if let Some(&ok) = self.words.get(word) {
            return Some(ok);
        }
        *budget = budget.checked_sub(1)?;
        let ok = checker.correct(word);
        if self.words.len() >= MAX_CACHED {
            self.words.clear();
        }
        self.words.insert(word.to_string(), ok);
        Some(ok)
    }

    fn forget_marks(&mut self) {
        self.words.clear();
        self.boxes.clear();
        self.target = None;
    }
}

/// Nothing typed may outlive the sign-in: the boxes' texts and the checked words go (the words the user chose to ignore stay until quit).
pub fn forget() {
    STATE.with_borrow_mut(State::forget_marks);
}

/// Why spell check cannot work here (the setting is greyed with it).
pub fn unavailable() -> Option<&'static str> {
    STATE.with_borrow_mut(|s| s.checker()).is_none().then_some(if cfg!(target_os = "linux") {
        "no UTF-8 Hunspell dictionary for your language was found (for example the hunspell-en-us package)."
    } else {
        "this computer has no spell checker for your language."
    })
}

/// The words of a draft worth checking, with their places in characters. Code, links, addresses, names (@, #, ~), :emoji:,
/// anything with a digit and slash commands are left out.
pub fn words(text: &str) -> Vec<(Range<usize>, &str)> {
    let mut out = Vec::new();
    if text.chars().nth(MAX_TEXT).is_some() || text.starts_with('/') {
        return out;
    }
    let code = code_spans(text);
    let (mut byte, mut chars) = (0, 0);
    for piece in text.split_inclusive(|c: char| c.is_whitespace() || "()[]<>".contains(c)) {
        let start = byte;
        byte += piece.len();
        let at = chars;
        chars += piece.chars().count();
        if code.iter().any(|r| start < r.end && byte > r.start) || skipped(piece) {
            continue;
        }
        let apostrophe = |c: char| c == '\'' || c == '’';
        let mut n = at;
        for part in piece.split_inclusive(|c: char| !(in_word(c) || apostrophe(c))) {
            let from = part.trim_start_matches(|c: char| !c.is_alphabetic());
            let lead = part.chars().count() - from.chars().count();
            let word = from.trim_end_matches(|c: char| !in_word(c));
            let len = word.chars().count();
            if (2..=MAX_WORD).contains(&len) {
                out.push((n + lead..n + lead + len, word));
            }
            n += part.chars().count();
        }
    }
    out
}

/// A letter, or what belongs inside a word without being one: combining marks (a decomposed "ï" is two characters), the soft hyphen
/// and the zero-width joiners. (Ranges of the common scripts, not a table.)
fn in_word(c: char) -> bool {
    c.is_alphabetic() || matches!(c, '\u{ad}' | '\u{200c}' | '\u{200d}' | '\u{300}'..='\u{36f}' | '\u{483}'..='\u{489}' | '\u{591}'..='\u{5c7}' | '\u{610}'..='\u{61a}' | '\u{64b}'..='\u{65f}' | '\u{6d6}'..='\u{6ed}' | '\u{900}'..='\u{963}' | '\u{971}'..='\u{dff}' | '\u{e31}' | '\u{e34}'..='\u{e3a}' | '\u{e47}'..='\u{e4e}' | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}' | '\u{20d0}'..='\u{20ff}' | '\u{3099}'..='\u{309a}' | '\u{fe20}'..='\u{fe2f}')
}

/// A word as the checker, the ignore list and the dictionary know it.
fn plain(word: &str) -> String {
    word.replace('’', "'").replace('\u{ad}', "")
}

/// Is this run of non-blank text something that is not prose?
fn skipped(piece: &str) -> bool {
    let p = piece.trim_matches(|c: char| c.is_whitespace() || "\"'()[]<>{}*_.,;:!?".contains(c));
    let emoji = piece.matches(':').count() >= 2;
    let dotted = p.split('.').collect::<Vec<_>>().windows(2).any(|w| w[0].ends_with(|c: char| c.is_alphanumeric() || in_word(c)) && w[1].starts_with(char::is_alphanumeric));
    emoji || dotted || p.contains("://") || p.contains(['@', '_', '/', '\\']) || p.contains(|c: char| c.is_numeric()) || p.starts_with('#') || (p.starts_with('~') && !p.starts_with("~~"))
}

/// Byte ranges of `inline code` and fenced blocks. An unclosed fence runs to the end; a lone backtick is just a character.
fn code_spans(text: &str) -> Vec<Range<usize>> {
    let ticks = |from: usize| text[from..].find('`').map(|i| (from + i, text[from + i..].bytes().take_while(|&b| b == b'`').count()));
    let mut out = Vec::new();
    let mut from = 0;
    while let Some((start, n)) = ticks(from) {
        let mut after = start + n;
        let end = loop {
            match ticks(after) {
                Some((i, m)) if m == n => break Some(i + m),
                Some((i, m)) => after = i + m,
                None => break None,
            }
        };
        match end {
            Some(end) => out.push(start..end),
            None if n >= 3 => out.push(start..text.len()),
            None => {}
        }
        from = end.unwrap_or(start + n);
    }
    out
}

/// Underline the misspellings of the box just shown, and offer suggestions on a right click or Cmd/Ctrl+; on a word.
/// `text` is the box's own text: a chosen suggestion is written into it.
pub fn mark(ui: &mut egui::Ui, out: &TextEditOutput, text: &mut String) {
    if !ENABLED.get() {
        return;
    }
    let r = &out.response.response;
    let id = r.id;
    let Some(checker) = STATE.with_borrow_mut(State::checker) else { return };
    let origin = out.galley_pos - egui::vec2(out.galley.rect.left(), 0.0);
    let cursor = out.cursor_range.filter(|_| r.has_focus()).map(|c| usize::from(c.primary.index));
    let key = r.has_focus() && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Semicolon));
    let click = r.secondary_clicked().then(|| r.interact_pointer_pos()).flatten().map(|p| usize::from(out.galley.cursor_from_pos(p - origin).index));

    let target = STATE.with_borrow_mut(|s| {
        refresh(s, ui.ctx(), &*checker, id, out);
        let misses = &s.boxes[&id].misses;
        let painter = ui.painter().with_clip_rect(out.text_clip_rect.expand(2.0));
        for m in misses {
            // the word still being typed is not marked
            if cursor != Some(m.range.end) {
                painter.line_segment(m.line.map(|p| origin + p.to_vec2()), Stroke::new(1.5, crate::pal().error));
            }
        }
        let at = click.or(cursor.filter(|_| key));
        let found = at.and_then(|at| misses.iter().find(|m| m.range.start <= at && at <= m.range.end));
        if r.secondary_clicked() || key {
            let waiting = |m: &Miss| Some(Rc::new(checker.suggest(&plain(&m.word), ui.ctx())));
            s.target = found.map(|m| Target { id, range: m.range.clone(), word: m.word.clone(), suggestions: vec![], waiting: waiting(m) });
        }
        if let Some(t) = &mut s.target {
            t.poll();
        }
        s.target.clone().filter(|t| t.id == id)
    });
    let Some(t) = target else { return };
    let open = (key || r.secondary_clicked()).then_some(egui::SetOpenCommand::Bool(true));
    let at = origin + out.galley.pos_from_cursor(CCursor::new(t.range.start)).left_bottom().to_vec2();
    let mut chosen = None;
    let (mut learn, mut ignore, mut inside) = (false, false, false);
    egui::Popup::menu(r).id(id.with("spell")).open_memory(open).at_position(at).show(|ui| {
        for (n, s) in t.suggestions.iter().take(6).enumerate() {
            let b = ui.button(s);
            if key && n == 0 {
                b.request_focus();
            }
            if b.clicked() {
                chosen = Some(s.clone());
                ui.close(); // (a key press does not close a menu by itself)
            }
        }
        if t.suggestions.is_empty() {
            // A button, to hold the focus: Enter closes the menu and does not send the message. The first suggestion takes its place, its id
            // and so its focus.
            let b = ui.button(egui::RichText::new(if t.waiting.is_some() { "Looking for suggestions…" } else { "No suggestions" }).color(ui.visuals().weak_text_color()));
            if key {
                b.request_focus();
            }
            if b.clicked() {
                ui.close();
            }
        }
        ui.separator();
        learn = ui.button("Add to dictionary").clicked();
        ignore = ui.button("Ignore").clicked();
        inside = ui.memory(|m| m.focused()).and_then(|f| ui.ctx().read_response(f)).is_some_and(|w| w.layer_id == ui.layer_id());
    });
    if !egui::Popup::is_id_open(ui.ctx(), id.with("spell")) {
        STATE.with_borrow_mut(|s| s.target = None);
        if inside || ui.memory(|m| m.focused()).is_none() {
            r.request_focus(); // the menu had it (Esc has already dropped it)
        }
    }
    if let Some(new) = chosen
        && let Some(end) = replace(text, t.range.clone(), &t.word, &new)
    {
        crate::composer::set_selection(ui.ctx(), id, (end, end));
    }
    if learn || ignore {
        if learn && !crate::store::demo() {
            checker.learn(&plain(&t.word));
        }
        STATE.with_borrow_mut(|s| {
            s.ignored.insert(plain(&t.word)); // also after learning: at once, whatever the checker does with it
            s.forget_marks();
        });
        r.request_focus();
        ui.ctx().request_repaint();
    }
}

/// Bring the box's marks up to date: only when its layout changed, or words were left over from the last frame.
fn refresh(s: &mut State, ctx: &egui::Context, checker: &dyn Checker, id: egui::Id, out: &TextEditOutput) {
    let job = &out.galley.job;
    if s.boxes.get(&id).is_some_and(|m| m.pending.is_none() && Arc::ptr_eq(&m.job, job)) {
        return;
    }
    let (mut misses, from) = s.boxes.remove(&id).filter(|m| Arc::ptr_eq(&m.job, job)).map_or_else(Default::default, |m| (m.misses, m.pending.unwrap_or(0)));
    let (mut pending, mut budget) = (None, PER_FRAME);
    for (n, (range, word)) in words(&job.text).into_iter().enumerate().skip(from) {
        match s.correct(checker, &plain(word), &mut budget) {
            None => {
                pending = Some(n);
                break;
            }
            Some(true) => {}
            Some(false) => {
                let start = out.galley.pos_from_cursor(CCursor { index: range.start.into(), prefer_next_row: true });
                let end = out.galley.pos_from_cursor(CCursor { index: range.end.into(), prefer_next_row: false });
                // shortcut: a word broken across two rows (longer than the box is wide) is not marked
                if start.bottom() == end.bottom() {
                    misses.push(Miss { range, word: word.to_string(), line: [start.left_bottom(), end.left_bottom()] });
                }
                if misses.len() == MAX_MARKS {
                    break;
                }
            }
        }
    }
    if pending.is_some() {
        ctx.request_repaint();
    }
    if s.boxes.len() >= 8 {
        s.boxes.clear(); // the boxes on screen: channel, thread and an edit
    }
    s.boxes.insert(id, Marks { job: job.clone(), misses, pending });
}

/// Put `new` where `old` is, only if it is still there (the draft may have changed under the open menu). Returns the new word's end.
fn replace(text: &mut String, range: Range<usize>, old: &str, new: &str) -> Option<usize> {
    let byte = |n: usize| text.char_indices().map(|c| c.0).chain([text.len()]).nth(n);
    let (a, b) = (byte(range.start)?, byte(range.end)?);
    if text.get(a..b) != Some(old) {
        return None;
    }
    text.replace_range(a..b, new);
    Some(range.start + new.chars().count())
}

#[cfg(all(target_os = "macos", not(test)))]
fn open() -> Option<Rc<dyn Checker>> {
    Some(Rc::new(mac::open()))
}

#[cfg(all(windows, not(test)))]
fn open() -> Option<Rc<dyn Checker>> {
    spell_win::Checker::open().map(|c| Rc::new(c) as Rc<dyn Checker>)
}

#[cfg(all(unix, not(target_os = "macos"), not(test)))]
fn open() -> Option<Rc<dyn Checker>> {
    hunspell::Hunspell::open().map(|c| Rc::new(c) as Rc<dyn Checker>)
}

/// Tests never touch the computer's checker: they put their own in `STATE`.
#[cfg(test)]
fn open() -> Option<Rc<dyn Checker>> {
    None
}

#[cfg(windows)]
impl Checker for spell_win::Checker {
    fn correct(&self, word: &str) -> bool {
        self.correct(word)
    }
    fn suggest(&self, word: &str, _: &egui::Context) -> mpsc::Receiver<Vec<String>> {
        // shortcut: asked on the UI thread, like macOS (median 5 ms there, not measured on Windows); the checker belongs to this thread
        ready(self.suggest(word))
    }
    fn learn(&self, word: &str) {
        self.learn(word)
    }
}

#[cfg(all(target_os = "macos", not(test)))]
mod mac {
    use objc2_app_kit::NSSpellChecker;
    use objc2_foundation::{NSRange, NSString};

    /// The system's checker: the user's first language and their dictionary of learned words.
    pub struct Mac;

    pub fn open() -> Mac {
        // shortcut: one language. Words are asked one at a time, and guessing a language from one word accepts "plese" and "teh";
        // checking several languages needs the whole text handed to the checker (an unsafe call).
        NSSpellChecker::sharedSpellChecker().setAutomaticallyIdentifiesLanguages(false);
        Mac
    }

    impl super::Checker for Mac {
        fn correct(&self, word: &str) -> bool {
            NSSpellChecker::sharedSpellChecker().checkSpellingOfString_startingAt(&NSString::from_str(word), 0).length == 0
        }

        fn suggest(&self, word: &str, _: &eframe::egui::Context) -> std::sync::mpsc::Receiver<Vec<String>> {
            // shortcut: on the UI thread (median 5 ms, worst 12): AppKit's checker belongs to it
            let word = NSString::from_str(word);
            let all = NSRange::new(0, word.length());
            let found = NSSpellChecker::sharedSpellChecker().guessesForWordRange_inString_language_inSpellDocumentWithTag(all, &word, None, 0);
            super::ready(found.map_or_else(Vec::new, |list| list.iter().take(8).map(|s| s.to_string()).collect()))
        }

        fn learn(&self, word: &str) {
            NSSpellChecker::sharedSpellChecker().learnWord(&NSString::from_str(word));
        }
    }
}

/// Linux has no spell-check service: read the installed Hunspell dictionary. Also built for tests on the other systems.
#[cfg(any(all(unix, not(target_os = "macos")), test))]
mod hunspell {
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, PoisonError, RwLock, mpsc};

    const MAX_FILE: u64 = 20 << 20;
    const MAX_OWN: usize = 5_000;

    pub struct Hunspell {
        /// Shared with the pool, which works out suggestions. shortcut: "Add to dictionary" waits for one under way (about 10 to 30 ms).
        dict: Arc<RwLock<spellbook::Dictionary>>,
        /// Where added words are kept, one per line.
        own: Option<PathBuf>,
        latin_only: bool,
    }

    /// `en_US.UTF-8` and the like, from the usual variables; US English when none says.
    pub fn language(var: impl Fn(&str) -> Option<String>) -> String {
        let l = ["LC_ALL", "LC_MESSAGES", "LANG"].into_iter().find_map(|k| var(k).filter(|v| !v.is_empty())).unwrap_or_default();
        let l = l.split(['.', '@']).next().unwrap_or_default();
        // it becomes a file name
        if l.contains('_') && l.chars().all(|c| c.is_ascii_alphabetic() || c == '_') { l.to_string() } else { "en_US".to_string() }
    }

    fn read(p: &Path) -> Option<String> {
        // shortcut: UTF-8 dictionaries only; older ISO-8859 ones are passed over
        std::fs::metadata(p).ok().filter(|m| m.is_file() && m.len() <= MAX_FILE)?;
        std::fs::read_to_string(p).ok()
    }

    impl Hunspell {
        #[cfg_attr(test, allow(dead_code))]
        pub fn open() -> Option<Self> {
            let lang = language(|k| std::env::var(k).ok());
            let dirs = ["/usr/share/hunspell", "/usr/share/myspell", "/usr/share/myspell/dicts"];
            let own = dirs::config_dir().map(|d| d.join("matterless").join("dictionary.txt"));
            Self::find(&dirs.map(Path::new), &lang, own)
        }

        /// US English only when the language has no dictionary at all: one that cannot be read must not turn into "every word is wrong".
        pub fn find(dirs: &[&Path], lang: &str, own: Option<PathBuf>) -> Option<Self> {
            for l in [lang, "en_US"] {
                let there: Vec<PathBuf> = dirs.iter().map(|d| d.join(l)).filter(|s| s.with_extension("dic").exists()).collect();
                if !there.is_empty() {
                    return there.iter().find_map(|s| Self::load(s, l, own.clone()));
                }
            }
            None
        }

        pub fn load(stem: &Path, lang: &str, own: Option<PathBuf>) -> Option<Self> {
            let (aff, dic) = (read(&stem.with_extension("aff"))?, read(&stem.with_extension("dic"))?);
            let mut dict = spellbook::Dictionary::new(&aff, &dic).ok()?;
            for word in own.as_deref().and_then(read).iter().flat_map(|t| t.lines()).take(MAX_OWN) {
                let _ = dict.add(word);
            }
            Some(Self { dict: Arc::new(RwLock::new(dict)), own, latin_only: lang.starts_with("en") })
        }
    }

    impl super::Checker for Hunspell {
        fn correct(&self, word: &str) -> bool {
            // an English dictionary knows nothing about other scripts
            (self.latin_only && word.chars().any(|c| c > '\u{24f}' && c != '’')) || self.dict.read().unwrap_or_else(PoisonError::into_inner).check(word)
        }

        fn suggest(&self, word: &str, ctx: &eframe::egui::Context) -> mpsc::Receiver<Vec<String>> {
            let (tx, rx) = mpsc::channel();
            let (dict, word, ctx) = (self.dict.clone(), word.to_string(), ctx.clone());
            crate::worker::compute(ctx, move || {
                let mut out = Vec::new();
                dict.read().unwrap_or_else(PoisonError::into_inner).suggest(&word, &mut out);
                out.truncate(8);
                let _ = tx.send(out); // (nobody listens any more: the menu was closed or is for another word)
            });
            rx
        }

        fn learn(&self, word: &str) {
            let _ = self.dict.write().unwrap_or_else(PoisonError::into_inner).add(word);
            let Some(p) = &self.own else { return };
            // a list that cannot be read (hand-edited into another encoding, say) is left alone, not overwritten
            let mut all = match std::fs::read_to_string(p) {
                Ok(all) => all,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(_) => return,
            };
            if all.lines().count() < MAX_OWN {
                if !all.is_empty() && !all.ends_with('\n') {
                    all.push('\n');
                }
                all.push_str(word);
                all.push('\n');
                let _ = crate::store::write_private(p, all.as_bytes(), false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str) -> Vec<&str> {
        words(text).into_iter().map(|w| w.1).collect()
    }

    #[test]
    fn prose_is_split_into_words_and_the_rest_left_out() {
        assert_eq!(found("Helo, wrold! It's *fine* (don’t) 'quoted' ~~gone~~"), ["Helo", "wrold", "It's", "fine", "don’t", "quoted", "gone"]);
        assert_eq!(found("@bob.smith see ~town-square #tag :smile_cat: http://x.io/abcd www.exmple.com me@ex.org a b4 snake_case file.txt"), ["see"]);
        assert_eq!(found("[the docs](https://exmple.com/pge) end."), ["the", "docs", "end"]);
        assert_eq!(found("one `cde hre` two ```\nfn mian()\n``` three"), ["one", "two", "three"]);
        assert_eq!(found("lone ` tick here"), ["lone", "tick", "here"]);
        assert_eq!(found("open ```\nlet x"), ["open"]);
        assert!(found("/invite bobb").is_empty());
        assert!(found(&"word ".repeat(MAX_TEXT)).is_empty());
    }

    #[test]
    fn marks_and_joiners_stay_inside_their_word() {
        let nfd = "nai\u{308}ve cafe\u{301}. co\u{ad}operate \u{915}\u{94d}\u{200d}\u{937} \u{301}abc";
        assert_eq!(found(nfd), ["nai\u{308}ve", "cafe\u{301}", "co\u{ad}operate", "\u{915}\u{94d}\u{200d}\u{937}", "abc"]);
        for (r, w) in words(nfd) {
            assert_eq!(nfd.chars().skip(r.start).take(r.len()).collect::<String>(), w);
        }
        assert_eq!(plain("don’t co\u{ad}operate"), "don't cooperate");
    }

    #[test]
    fn the_length_limit_is_in_characters() {
        assert_eq!(words(&"да ".repeat(5_000)).len(), 5_000); // 25 000 bytes, 15 000 characters
    }

    #[test]
    fn ignore_and_add_work_for_a_curly_apostrophe() {
        let fake = Rc::new(Fake(Cell::new(0)));
        let mut s = State::default();
        s.ignored.insert(plain("dont’t"));
        assert_eq!(s.correct(&*fake, &plain("dont’t"), &mut 1), Some(true));
        assert_eq!(fake.0.get(), 0);
    }

    #[test]
    fn esc_closes_the_suggestions_and_leaves_the_post_editor_open() {
        STATE.with_borrow_mut(|s| *s = State { checker: Some(Some(Rc::new(Fake(Cell::new(0))))), ..Default::default() });
        let ctx = egui::Context::default();
        let mut app = crate::App::new(ctx.clone(), Default::default(), Some(crate::demo::Run::for_scene("main")));
        let frame = |app: &mut crate::App, events: Vec<egui::Event>| {
            let input = egui::RawInput { events, screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0))), ..Default::default() };
            ctx.run_ui(input, |ui| app.main_ui(ui)).textures_delta.clear();
        };
        for _ in 0..8 {
            frame(&mut app, vec![]);
        }
        set_enabled(true);
        let me = app.my_id();
        let id = app.posts.iter().rev().find(|p| p.user_id == me && !p.is_system()).map(|p| p.id.clone()).expect("a post of mine");
        app.begin_edit(id, "wrold".into());
        for _ in 0..4 {
            frame(&mut app, vec![]);
        }
        let (box_id, mid) = STATE.with_borrow(|s| s.boxes.iter().find(|(_, m)| m.job.text == "wrold").map(|(id, m)| (*id, m.misses[0].line[0].lerp(m.misses[0].line[1], 0.5))).expect("the editor is marked"));
        let at = ctx.read_response(box_id).expect("drawn").rect.min + egui::vec2(4.0 + mid.x, 2.0 + mid.y - 6.0);
        let button = |button, pressed| egui::Event::PointerButton { pos: at, button, pressed, modifiers: Default::default() };
        frame(&mut app, vec![egui::Event::PointerMoved(at), button(egui::PointerButton::Secondary, true)]);
        frame(&mut app, vec![button(egui::PointerButton::Secondary, false)]);
        frame(&mut app, vec![]);
        assert!(egui::Popup::is_id_open(&ctx, box_id.with("spell")), "the menu is open");
        frame(&mut app, vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
        frame(&mut app, vec![]);
        assert!(!egui::Popup::is_id_open(&ctx, box_id.with("spell")), "Esc closed the menu");
        frame(&mut app, vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]); // still held: egui marks it a repeat
        assert!(app.editing.borrow().is_some(), "and the edit goes on");
        set_enabled(false);
        STATE.with_borrow_mut(|s| *s = State::default());
    }

    #[test]
    fn places_are_in_characters() {
        let text = "né 'wörd' ok";
        for (r, w) in words(text) {
            assert_eq!(text.chars().skip(r.start).take(r.len()).collect::<String>(), w);
        }
        assert_eq!(words(text).len(), 3);
    }

    #[test]
    fn a_suggestion_replaces_only_the_word_it_was_made_for() {
        let mut t = "né wrold ok".to_string();
        assert_eq!(replace(&mut t, 3..8, "wrold", "world"), Some(8));
        assert_eq!(t, "né world ok");
        assert_eq!(replace(&mut t, 3..8, "wrold", "word"), None);
        assert_eq!(replace(&mut t, 30..35, "wrold", "word"), None);
        assert_eq!(t, "né world ok");
    }

    struct Fake(Cell<usize>);
    impl Checker for Fake {
        fn correct(&self, word: &str) -> bool {
            self.0.set(self.0.get() + 1);
            word != "wrold"
        }
        fn suggest(&self, _: &str, _: &egui::Context) -> mpsc::Receiver<Vec<String>> {
            ready(vec!["world".into()])
        }
        fn learn(&self, _: &str) {}
    }

    #[test]
    fn each_word_is_asked_once_and_an_unchanged_box_is_not_read_again() {
        let fake = Rc::new(Fake(Cell::new(0)));
        STATE.with_borrow_mut(|s| *s = State { checker: Some(Some(fake.clone())), ..Default::default() });
        set_enabled(true);
        let ctx = egui::Context::default();
        let mut text = "hello wrold wrold".to_string();
        let id = Cell::new(egui::Id::NULL);
        let frame = |text: &mut String| {
            let mut shown = ctx.run_ui(Default::default(), |ui| {
                let out = egui::TextEdit::multiline(text).show(ui);
                id.set(out.response.response.id);
                mark(ui, &out, text);
            });
            shown.textures_delta.clear();
        };
        for _ in 0..4 {
            frame(&mut text);
        }
        assert_eq!(fake.0.get(), 2);
        let job = STATE.with_borrow(|s| {
            let m = &s.boxes[&id.get()];
            assert_eq!(m.misses.iter().map(|m| m.range.clone()).collect::<Vec<_>>(), [6..11, 12..17]);
            assert!(m.misses.iter().all(|m| m.line[1].x > m.line[0].x));
            m.job.clone()
        });
        frame(&mut text);
        STATE.with_borrow(|s| assert!(Arc::ptr_eq(&job, &s.boxes[&id.get()].job), "the layout is kept between frames"));
        // a draft with more new words than one frame's budget is finished over the next frames
        text = (0..PER_FRAME + 50).map(|n| format!("{}{} ", (b'a' + (n / 26) as u8) as char, (b'a' + (n % 26) as u8) as char)).collect();
        frame(&mut text);
        STATE.with_borrow(|s| assert!(s.boxes[&id.get()].pending.is_some()));
        frame(&mut text);
        STATE.with_borrow(|s| assert!(s.boxes[&id.get()].pending.is_none()));
        // the longest draft, with a cache that overflows on the way: still finished, each word asked once
        let before = fake.0.get();
        STATE.with_borrow_mut(|s| s.words = (0..MAX_CACHED - 150).map(|n| (n.to_string(), true)).collect());
        let abc = |n: usize| (b'a' + (n % 26) as u8) as char;
        text = (0..4_900).map(|n| format!("{}{}{} ", abc(n / 676), abc(n / 26), abc(n))).collect();
        for _ in 0..4_900 / PER_FRAME + 1 {
            frame(&mut text);
        }
        STATE.with_borrow(|s| assert!(s.boxes[&id.get()].pending.is_none(), "the check ends"));
        assert_eq!(fake.0.get() - before, 4_900);
        const { assert!(MAX_CACHED > MAX_TEXT / 3) }; // the longest draft fits
        set_enabled(false);
        STATE.with_borrow_mut(|s| *s = State::default());
    }

    #[test]
    fn nothing_typed_is_kept_after_a_sign_out_or_a_server_switch() {
        for switch in [false, true] {
            STATE.with_borrow_mut(|s| *s = State { checker: Some(Some(Rc::new(Fake(Cell::new(0))))), ..Default::default() });
            set_enabled(true);
            let mut app = crate::App::new(egui::Context::default(), Default::default(), Some(crate::demo::Run::for_scene("main")));
            app.drain();
            app.ctx.run_ui(Default::default(), |ui| {
                let mut text = "secret wrold".to_string();
                let out = egui::TextEdit::multiline(&mut text).show(ui);
                mark(ui, &out, &mut text);
            }).textures_delta.clear();
            STATE.with_borrow(|s| assert!(!s.boxes.is_empty() && s.words.contains_key("secret")));
            if switch {
                (app.logged_in, app.stay, app.server) = (true, true, "https://a.test".into());
                app.switch_server(crate::servers::Act::Add);
                assert!(!app.logged_in, "{}", app.status);
            } else {
                app.sign_out();
            }
            STATE.with_borrow(|s| assert!(s.boxes.is_empty() && s.words.is_empty() && s.target.is_none(), "switch: {switch}"));
        }
        set_enabled(false);
        STATE.with_borrow_mut(|s| *s = State::default());
    }

    #[test]
    fn a_suggestion_can_be_taken_with_the_keyboard_and_with_the_pointer() {
        STATE.with_borrow_mut(|s| *s = State { checker: Some(Some(Rc::new(Fake(Cell::new(0))))), ..Default::default() });
        set_enabled(true);
        for pointer in [false, true] {
            let ctx = egui::Context::default();
            let mut text = "say wrold now".to_string();
            let id = egui::Id::NULL.with("box");
            let spot = Cell::new(egui::Pos2::ZERO);
            let frame = |events: Vec<egui::Event>, text: &mut String| {
                let input = egui::RawInput { events, screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 400.0))), ..Default::default() };
                let mut shown = ctx.run_ui(input, |ui| {
                    let out = egui::TextEdit::multiline(text).id(id).show(ui);
                    spot.set(out.galley_pos + out.galley.pos_from_cursor(CCursor::new(6)).center().to_vec2());
                    mark(ui, &out, text);
                });
                shown.textures_delta.clear();
            };
            frame(vec![], &mut text);
            if pointer {
                let button = |pos, button, pressed| egui::Event::PointerButton { pos, button, pressed, modifiers: Default::default() };
                let at = spot.get();
                frame(vec![egui::Event::PointerMoved(at), button(at, egui::PointerButton::Secondary, true)], &mut text);
                frame(vec![button(at, egui::PointerButton::Secondary, false)], &mut text);
                frame(vec![], &mut text);
                assert!(egui::Popup::is_id_open(&ctx, id.with("spell")), "the menu is open");
                assert_eq!(STATE.with_borrow(|s| s.target.as_ref().map(|t| t.word.clone())), Some("wrold".into()));
            } else {
                crate::composer::set_selection(&ctx, id, (6, 6));
                frame(vec![], &mut text);
                let key = |key, modifiers| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
                frame(vec![key(egui::Key::Semicolon, egui::Modifiers::COMMAND)], &mut text);
                frame(vec![], &mut text);
                frame(vec![key(egui::Key::Enter, egui::Modifiers::NONE)], &mut text);
                frame(vec![], &mut text);
                assert_eq!(text, "say world now");
                assert!(!egui::Popup::is_id_open(&ctx, id.with("spell")), "the menu closed");
            }
        }
        set_enabled(false);
        STATE.with_borrow_mut(|s| *s = State::default());
    }

    /// Answers when the test says so.
    #[derive(Default)]
    struct Late(RefCell<Vec<mpsc::Sender<Vec<String>>>>);
    impl Checker for Late {
        fn correct(&self, word: &str) -> bool {
            word != "wrold"
        }
        fn suggest(&self, _: &str, _: &egui::Context) -> mpsc::Receiver<Vec<String>> {
            let (tx, rx) = mpsc::channel();
            self.0.borrow_mut().push(tx);
            rx
        }
        fn learn(&self, _: &str) {}
    }

    #[test]
    fn late_suggestions_fill_the_open_menu_and_stale_ones_are_dropped() {
        let late = Rc::new(Late::default());
        STATE.with_borrow_mut(|s| *s = State { checker: Some(Some(late.clone())), ..Default::default() });
        set_enabled(true);
        let ctx = egui::Context::default();
        let mut text = "say wrold now".to_string();
        let id = egui::Id::NULL.with("box");
        let key = |key, modifiers| vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }];
        let open = || key(egui::Key::Semicolon, egui::Modifiers::COMMAND);
        let enter = || key(egui::Key::Enter, egui::Modifiers::NONE);
        let frame = |events: Vec<egui::Event>, text: &mut String| {
            let input = egui::RawInput { events, screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 400.0))), ..Default::default() };
            let mut shown = ctx.run_ui(input, |ui| {
                let out = egui::TextEdit::multiline(text).id(id).show(ui);
                mark(ui, &out, text);
            });
            shown.textures_delta.clear();
        };
        let at_word = |text: &mut String| {
            crate::composer::set_selection(&ctx, id, (6, 6));
            frame(vec![], text);
            frame(vec![], text);
        };
        // Enter before the answer closes the menu and does not reach the text
        at_word(&mut text);
        frame(open(), &mut text);
        assert!(!ctx.memory(|m| m.has_focus(id)), "the text has lost the focus at once");
        frame(vec![], &mut text);
        frame(enter(), &mut text);
        frame(vec![], &mut text);
        assert!(!egui::Popup::is_id_open(&ctx, id.with("spell")) && text == "say wrold now", "{text}");
        // asked again: the first answer has nobody to go to, the second fills the menu and Enter takes it
        at_word(&mut text);
        frame(open(), &mut text);
        frame(vec![], &mut text);
        assert!(late.0.borrow()[0].send(vec!["stale".into()]).is_err());
        late.0.borrow()[1].send(vec!["world".into()]).unwrap();
        frame(vec![], &mut text);
        frame(enter(), &mut text);
        frame(vec![], &mut text);
        assert_eq!(text, "say world now");
        // no answer at all (refused, or it died): "No suggestions" keeps the focus, and Enter or Esc gives it back to the text
        for (waiting, close) in [(false, enter()), (true, enter()), (false, key(egui::Key::Escape, egui::Modifiers::NONE)), (true, key(egui::Key::Escape, egui::Modifiers::NONE))] {
            text = "say wrold now".into();
            at_word(&mut text);
            frame(open(), &mut text);
            for _ in 0..3 {
                if !waiting {
                    late.0.borrow_mut().clear();
                }
                frame(vec![], &mut text);
                assert!(egui::Popup::is_id_open(&ctx, id.with("spell")) && !ctx.memory(|m| m.has_focus(id)), "Enter cannot reach the text");
            }
            STATE.with_borrow(|s| assert_eq!(s.target.as_ref().unwrap().waiting.is_some(), waiting));
            frame(close, &mut text);
            frame(vec![], &mut text);
            assert!(!egui::Popup::is_id_open(&ctx, id.with("spell")) && ctx.memory(|m| m.has_focus(id)), "waiting: {waiting}");
            assert_eq!(text, "say wrold now");
        }
        // "Add to dictionary" and "Ignore" give the focus back too
        for tabs in [1, 2] {
            STATE.with_borrow_mut(|s| (s.ignored.clear(), s.forget_marks()));
            at_word(&mut text);
            frame(open(), &mut text);
            frame(vec![], &mut text);
            for _ in 0..tabs {
                frame(key(egui::Key::Tab, egui::Modifiers::NONE), &mut text);
            }
            frame(enter(), &mut text);
            STATE.with_borrow(|s| assert!(s.ignored.contains("wrold"), "{tabs} tabs"));
            frame(vec![], &mut text);
            assert!(ctx.memory(|m| m.has_focus(id)), "{tabs} tabs");
        }
        STATE.with_borrow_mut(|s| (s.ignored.clear(), s.forget_marks()));
        at_word(&mut text);
        // what was typed is forgotten (sign-out): a late answer too
        frame(open(), &mut text);
        assert!(!late.0.borrow().is_empty());
        forget();
        STATE.with_borrow(|s| assert!(s.target.is_none()));
        assert!(late.0.borrow().iter().all(|tx| tx.send(vec![]).is_err()));
        set_enabled(false);
        STATE.with_borrow_mut(|s| *s = State::default());
    }

    #[test]
    fn a_held_enter_never_sends_after_the_menu_and_sends_once_without_it() {
        let ctx = egui::Context::default();
        let mut app = crate::App::new(ctx.clone(), Default::default(), Some(crate::demo::Run::for_scene("main")));
        let frame = |app: &mut crate::App, events: Vec<egui::Event>| {
            let input = egui::RawInput { events, screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0))), ..Default::default() };
            ctx.run_ui(input, |ui| app.main_ui(ui)).textures_delta.clear();
        };
        let key = |key, pressed, modifiers| vec![egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }];
        let enter = |pressed| key(egui::Key::Enter, pressed, egui::Modifiers::NONE);
        for _ in 0..8 {
            frame(&mut app, vec![]);
        }
        set_enabled(true);
        let id = app.box_ids[0].expect("the message box");
        let checkers: [(Rc<dyn Checker>, &str); 2] = [(Rc::new(Late::default()), "say wrold now"), (Rc::new(Fake(Cell::new(0))), "say world now")];
        for (checker, left) in checkers {
            STATE.with_borrow_mut(|s| *s = State { checker: Some(Some(checker)), ..Default::default() });
            app.draft = "say wrold now".into();
            crate::composer::set_selection(&ctx, id, (6, 6));
            frame(&mut app, vec![]);
            frame(&mut app, vec![]);
            frame(&mut app, key(egui::Key::Semicolon, true, egui::Modifiers::COMMAND));
            frame(&mut app, key(egui::Key::Semicolon, false, egui::Modifiers::COMMAND));
            assert!(egui::Popup::is_id_open(&ctx, id.with("spell")), "the menu is open");
            for _ in 0..6 {
                frame(&mut app, enter(true)); // held: egui marks all but the first as repeats
            }
            assert!(!egui::Popup::is_id_open(&ctx, id.with("spell")) && ctx.memory(|m| m.has_focus(id)));
            assert_eq!(app.draft, left, "not sent, and no line break");
            frame(&mut app, enter(false));
            frame(&mut app, enter(true));
            assert_eq!(app.draft, "", "a new press sends");
            app.draft = "the next one".into();
            for _ in 0..3 {
                frame(&mut app, enter(true));
            }
            assert_eq!(app.draft, "the next one", "still held: nothing more is sent");
            frame(&mut app, enter(false));
        }
        set_enabled(false);
        STATE.with_borrow_mut(|s| *s = State::default());
    }

    #[test]
    fn the_hunspell_dictionary_checks_suggests_and_keeps_added_words() {
        let dir = std::env::temp_dir().join(format!("matterless-spell-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("en_US.aff"), "SET UTF-8\nTRY abcdefghijklmnopqrstuvwxyz\n").unwrap();
        std::fs::write(dir.join("en_US.dic"), "2\nhello\nworld\n").unwrap();
        let (stem, own) = (dir.join("en_US"), dir.join("own.txt"));
        let h = hunspell::Hunspell::load(&stem, "en_US", Some(own.clone())).unwrap();
        assert!(h.correct("hello") && h.correct("日本") && !h.correct("wrold"));
        assert!(h.suggest("wrold", &egui::Context::default()).recv_timeout(std::time::Duration::from_secs(30)).unwrap().contains(&"world".to_string()));
        h.learn("matterless");
        assert!(h.correct("matterless"));
        assert!(hunspell::Hunspell::load(&stem, "en_US", Some(own)).unwrap().correct("matterless"));
        let find = |lang| hunspell::Hunspell::find(&[dir.as_path()], lang, None);
        assert!(find("de_DE").is_some(), "no German dictionary: English");
        std::fs::write(dir.join("fr_FR.aff"), "SET ISO8859-1\n").unwrap();
        std::fs::write(dir.join("fr_FR.dic"), b"1\n\xe9t\xe9\n").unwrap();
        assert!(find("fr_FR").is_none(), "an unreadable French dictionary is not replaced by English");
        std::fs::remove_dir_all(&dir).unwrap();
        let lang = |v: &'static str| hunspell::language(move |k| (k == "LANG").then(|| v.to_string()));
        assert_eq!([lang("de_DE.UTF-8"), lang("C"), lang("../../x_y")], ["de_DE", "en_US", "en_US"]);
    }
}
