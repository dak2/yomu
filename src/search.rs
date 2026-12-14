use super::*;
use regex_automata::{meta::Regex, util::syntax};
use std::io::Read;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::Duration;

const MAX_QUERY: usize = 512;

fn invalid_char(c: char) -> bool {
    c.is_control()
        || matches!(c,'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{200e}'|'\u{200f}'|'\u{061c}')
}

fn validate(query: &str) -> Result<(), String> {
    if query.is_empty() || query.chars().count() > MAX_QUERY {
        return Err(format!("Enter 1 to {MAX_QUERY} characters."));
    }
    if query.chars().any(invalid_char) {
        return Err("Use a single line without control characters.".into());
    }
    Ok(())
}

fn compile(query: &str, sensitive: bool, regex: bool) -> Result<Arc<Regex>, String> {
    validate(query)?;
    let expression = if regex {
        query.to_owned()
    } else {
        regex_syntax::escape(query)
    };
    Regex::builder()
        .syntax(
            syntax::Config::new()
                .utf8(true)
                .case_insensitive(!sensitive)
                .nest_limit(64),
        )
        .configure(
            Regex::config()
                .nfa_size_limit(Some(1024 * 1024))
                .dfa_size_limit(Some(1024 * 1024))
                .hybrid_cache_capacity(1024 * 1024),
        )
        .build(&expression)
        .map(Arc::new)
        .map_err(|err| {
            err.syntax_error()
                .and_then(|e| e.to_string().lines().last().map(str::to_owned))
                .unwrap_or_else(|| "Pattern is too complex.".into())
        })
}

const LIMIT: usize = 1000;
const MAX_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Clone)]
pub struct Hit {
    pub path: Arc<PathBuf>,
    row: usize,
    pattern: Arc<Regex>,
    preview: String,
    matched: std::ops::Range<usize>,
}

impl Hit {
    pub fn locate(&self, doc: &Doc) -> Option<Location> {
        let line = doc.lines.get(self.row)?;
        let text = doc.line(self.row);
        let found = self.pattern.find(text)?;
        Some(Location {
            row: self.row,
            bytes: line + found.start()..line + found.end(),
        })
    }
}

pub struct Location {
    pub row: usize,
    pub bytes: std::ops::Range<usize>,
}

enum Update {
    Rows(Vec<Hit>),
    Done(bool),
    Invalid(String),
}

struct Task {
    cancel: Arc<AtomicBool>,
    rx: Receiver<Update>,
}

impl Drop for Task {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn scan(
    root: &Path,
    pattern: Arc<Regex>,
    current: Option<(PathBuf, String)>,
    cancel: &AtomicBool,
    mut emit: impl FnMut(Vec<Hit>),
) -> bool {
    let mut buffer = String::new();
    let mut batch = Vec::new();
    let mut total = 0;
    let mut last = Instant::now();
    let walker = ignore::WalkBuilder::new(root)
        .hidden(false)
        .require_git(false)
        .filter_entry(|entry| entry.file_name() != ".git")
        .build();
    for entry in walker.flatten() {
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let path = entry.path();
        let text = if let Some((_, text)) = current.as_ref().filter(|(p, _)| p == path) {
            text.as_str()
        } else {
            if entry.metadata().map_or(true, |m| m.len() > MAX_BYTES) {
                continue;
            }
            let Ok(file) = std::fs::File::open(path) else {
                continue;
            };
            buffer.clear();
            if file
                .take(MAX_BYTES + 1)
                .read_to_string(&mut buffer)
                .is_err()
                || buffer.len() as u64 > MAX_BYTES
                || buffer.as_bytes().contains(&0)
            {
                continue;
            }
            buffer.as_str()
        };
        let mut shared_path = None;
        for (row, original) in text.lines().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return false;
            }
            let Some(found) = pattern.find(original) else {
                continue;
            };
            let pos = found.start();
            let end = found.end();
            let path = shared_path.get_or_insert_with(|| Arc::new(path.to_owned()));
            let left = original[..pos]
                .char_indices()
                .rev()
                .nth(16)
                .map_or(0, |(i, _)| i);
            let right = original[end..]
                .char_indices()
                .nth(72)
                .map_or(original.len(), |(i, _)| end + i);
            let prefix = original[left..pos].trim_start();
            let suffix = original[end..right].trim_end();
            let matched = &original[pos..end];
            let highlighted = if matched.is_empty() {
                "│".to_string()
            } else if let Some((cut, _)) = matched.char_indices().nth(96) {
                format!("{}…", &matched[..cut])
            } else {
                matched.to_owned()
            };
            let preview = format!("{prefix}{highlighted}{suffix}");
            batch.push(Hit {
                path: path.clone(),
                row,
                pattern: pattern.clone(),
                preview,
                matched: prefix.len()..prefix.len() + highlighted.len(),
            });
            total += 1;
            if total == LIMIT {
                emit(batch);
                return true;
            }
            if batch.len() >= 64 || last.elapsed() >= Duration::from_millis(50) {
                emit(std::mem::take(&mut batch));
                last = Instant::now();
            }
        }
    }
    if !batch.is_empty() {
        emit(batch);
    }
    false
}

#[derive(Default)]
pub struct Search {
    pub open: bool,
    focus: bool,
    query: String,
    sensitive: bool,
    regex: bool,
    error: Option<String>,
    deadline: Option<Instant>,
    task: Option<Task>,
    hits: Vec<Hit>,
    limited: bool,
    selected: usize,
    reveal: bool,
    submit: bool,
    composing: bool,
}

impl Search {
    pub fn show(&mut self) {
        self.open = true;
        self.focus = true;
        self.refresh();
    }
    pub fn close(&mut self) {
        *self = Self {
            query: std::mem::take(&mut self.query),
            sensitive: self.sensitive,
            regex: self.regex,
            ..Default::default()
        };
    }
    fn refresh(&mut self) {
        self.task = None;
        self.error = None;
        self.hits.clear();
        self.limited = false;
        self.selected = 0;
        self.reveal = true;
        self.submit = false;
        self.deadline =
            (!self.query.is_empty()).then(|| Instant::now() + Duration::from_millis(160));
    }
    fn run(&mut self, ctx: &Context, root: &Path, source: Option<&Source>, doc: Option<&Doc>) {
        if let Some(when) = self.deadline {
            let wait = when.saturating_duration_since(Instant::now());
            if !wait.is_zero() {
                ctx.request_repaint_after(wait);
                return;
            }
            self.deadline = None;
            let current = match (source, doc) {
                (Some(Source::File(p)), Some(doc)) if doc.dirty() => {
                    Some((p.clone(), doc.text.clone()))
                }
                _ => None,
            };
            let (tx, rx) = channel();
            let cancel = Arc::new(AtomicBool::new(false));
            self.task = Some(Task {
                rx,
                cancel: cancel.clone(),
            });
            let root = root.to_path_buf();
            let query = self.query.clone();
            let sensitive = self.sensitive;
            let regex = self.regex;
            let ctx = ctx.clone();
            thread::spawn(move || {
                let pattern = match compile(&query, sensitive, regex) {
                    Ok(pattern) => pattern,
                    Err(error) => {
                        let _ = tx.send(Update::Invalid(error));
                        ctx.request_repaint();
                        return;
                    }
                };
                let limited = scan(&root, pattern, current, &cancel, |hits| {
                    let _ = tx.send(Update::Rows(hits));
                    ctx.request_repaint();
                });
                let _ = tx.send(Update::Done(limited));
                ctx.request_repaint();
            });
        }
        if let Some(task) = &self.task {
            for update in task.rx.try_iter() {
                match update {
                    Update::Rows(rows) => self.hits.extend(rows),
                    Update::Invalid(message) => {
                        self.error = Some(message);
                        self.task = None;
                        break;
                    }
                    Update::Done(limited) => {
                        self.limited = limited;
                        self.task = None;
                        break;
                    }
                }
            }
        }
    }

    pub fn draw(
        &mut self,
        ui: &mut Ui,
        root: &Path,
        source: Option<&Source>,
        doc: Option<&Doc>,
    ) -> Option<Hit> {
        let id = ui.id().with("project-query");
        let mut close = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Search project").strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                close = ui.small_button("×").on_hover_text("Close search").clicked();
                if ui
                    .selectable_label(self.regex, RichText::new(".*").monospace())
                    .on_hover_text("Use regular expression")
                    .clicked()
                {
                    self.regex = !self.regex;
                    self.refresh();
                    self.focus = true;
                }
                if ui
                    .selectable_label(self.sensitive, "Aa")
                    .on_hover_text("Match case")
                    .clicked()
                {
                    self.sensitive = !self.sensitive;
                    self.refresh();
                    self.focus = true;
                }
            });
        });
        if close {
            self.close();
            return None;
        }
        ui.add_space(8.);
        if self.focus {
            ui.memory_mut(|m| m.request_focus(id));
            self.focus = false;
        }
        let focused = ui.memory(|m| m.has_focus(id));
        let mut rejected = None;
        if focused {
            ui.input_mut(|i| {
                i.events.retain(|event| {
                    if let Event::Paste(value)
                    | Event::Text(value)
                    | Event::Ime(ImeEvent::Commit(value)) = event
                    {
                        if !value.is_empty() {
                            if let Err(message) = validate(value) {
                                rejected = Some(message);
                                return false;
                            }
                        }
                    }
                    true
                })
            });
        }
        let ime_event = focused
            && ui.input(|i| {
                i.events
                    .iter()
                    .any(|e| matches!(e, Event::Ime(ImeEvent::Commit(_) | ImeEvent::Preedit(_))))
            });
        if focused {
            ui.input(|i| {
                for event in &i.events {
                    match event {
                        Event::Ime(ImeEvent::Preedit(text)) => self.composing = !text.is_empty(),
                        Event::Ime(ImeEvent::Commit(_) | ImeEvent::Disabled) => {
                            self.composing = false
                        }
                        _ => {}
                    }
                }
            });
        } else {
            self.composing = false;
        }
        let key = |k| {
            focused
                && !ime_event
                && !self.composing
                && ui.input_mut(|i| i.consume_key(Modifiers::NONE, k))
        };
        let down = key(Key::ArrowDown);
        let up = key(Key::ArrowUp);
        let enter = key(Key::Enter);
        let r = ui.add(
            TextEdit::singleline(&mut self.query)
                .id(id)
                .desired_width(f32::INFINITY)
                .char_limit(MAX_QUERY + 1)
                .hint_text(if self.regex {
                    "Regular expression…"
                } else {
                    "Search text…"
                }),
        );
        if ime_event && r.lost_focus() {
            r.request_focus();
        }
        if r.changed() {
            self.refresh();
        }
        if let Some(message) = rejected {
            self.refresh();
            self.error = Some(message);
            self.deadline = None;
            self.composing = false;
        } else if enter {
            self.submit = true;
            self.deadline = self.deadline.map(|_| Instant::now());
        }
        if !self.composing {
            self.run(ui.ctx(), root, source, doc);
        }
        if down || up {
            self.selected = if down {
                (self.selected + 1).min(self.hits.len().saturating_sub(1))
            } else {
                self.selected.saturating_sub(1)
            };
            self.reveal = true;
        }
        let busy = self.deadline.is_some() || self.task.is_some();
        let status = match self.hits.len() {
            _ if self.query.is_empty() => "Type to search files".into(),
            0 if busy => "Searching…".into(),
            0 => "No matches".into(),
            n if self.limited => format!("First {n} matching lines"),
            n => format!(
                "{n} matching line{}{}",
                if n == 1 { "" } else { "s" },
                if busy { " · Searching…" } else { "" }
            ),
        };
        ui.add_space(7.);
        if let Some(error) = &self.error {
            ui.colored_label(palette().red, error);
        } else {
            ui.colored_label(palette().muted, status);
        }
        ui.add_space(6.);
        let mut choice = None;
        let mut scroll = ScrollArea::vertical().auto_shrink([false, false]);
        if self.reveal && !self.hits.is_empty() {
            scroll = scroll.vertical_scroll_offset(
                (self.selected as f32 * 48. - ui.available_height() / 2. + 24.).max(0.),
            );
            self.reveal = false;
        }
        ui.spacing_mut().item_spacing.y = 0.;
        scroll.show_rows(ui, 48., self.hits.len(), |ui, range| {
            for i in range {
                let hit = &self.hits[i];
                let path = hit.path.strip_prefix(root).unwrap_or(&hit.path);
                let (rect, r) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 48.), Sense::click());
                let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
                if i == self.selected || r.hovered() {
                    p.rect_filled(
                        rect.shrink(1.),
                        4.,
                        if i == self.selected {
                            palette().selection
                        } else {
                            palette().hover
                        },
                    );
                }
                let title = format!("{}  {}", hit.row + 1, path.display());
                p.text(
                    rect.min + vec2(6., 5.),
                    Align2::LEFT_TOP,
                    &title,
                    FontId::proportional(12.),
                    palette().muted,
                );
                let mut job = text::LayoutJob::default();
                for (part, color) in [
                    (&hit.preview[..hit.matched.start], palette().text),
                    (&hit.preview[hit.matched.clone()], palette().accent),
                    (&hit.preview[hit.matched.end..], palette().text),
                ] {
                    job.append(part, 0., TextFormat::simple(FontId::monospace(13.), color));
                }
                let line = ui.fonts(|f| f.layout_job(job));
                p.galley(rect.min + vec2(6., 23.), line, palette().text);
                if r.on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(title)
                    .clicked()
                {
                    self.selected = i;
                    choice = Some(hit.clone());
                }
            }
        });
        if self.submit && (!self.hits.is_empty() || !busy) {
            self.submit = false;
            choice = self.hits.get(self.selected).cloned();
        }
        choice
    }
}

pub fn button(ui: &mut Ui, open: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(30., 27.), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, open, "Search project"));
    let stroke = Stroke::new(
        1.6_f32,
        if open || response.hovered() {
            palette().accent
        } else {
            palette().muted
        },
    );
    let center = rect.center() - vec2(1.5, 1.5);
    ui.painter().circle_stroke(center, 5.7, stroke);
    ui.painter()
        .line_segment([center + vec2(4., 4.), center + vec2(9., 9.)], stroke);
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(if cfg!(target_os = "macos") {
            "Search project  ⌘ Shift F"
        } else {
            "Search project  Ctrl + Shift + F"
        })
        .clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn find(
        root: &Path,
        needle: &str,
        sensitive: bool,
        current: Option<(PathBuf, String)>,
    ) -> Vec<Hit> {
        let mut hits = Vec::new();
        scan(
            root,
            compile(needle, sensitive, false).unwrap(),
            current,
            &AtomicBool::new(false),
            |rows| hits.extend(rows),
        );
        hits
    }

    #[test]
    fn literals_and_expressions_use_distinct_matching_rules() {
        let literal = compile("a.b[1]", false, false).unwrap();
        assert!(literal.is_match("A.B[1]"));
        assert!(!literal.is_match("aXb1"));
        let pattern = compile(r"^fn\s+\w+\(", true, true).unwrap();
        assert!(pattern.is_match("fn run("));
        assert!(!pattern.is_match("FN run("));
        assert!(compile(r"^\p{Han}+$", true, true)
            .unwrap()
            .is_match("日本語"));
    }

    #[test]
    fn rejects_invalid_excessive_and_control_input() {
        for input in ["line\nbreak", "a\0b", "a\r", "\u{202e}abc", "\u{1b}"] {
            for regex in [false, true] {
                assert!(compile(input, false, regex).is_err());
            }
        }
        assert!(compile(&"a".repeat(MAX_QUERY + 1), true, false).is_err());
        assert!(compile("(", false, true).is_err());
        assert!(compile("a{99999999}", true, true).is_err());
        assert!(compile("(?-u:.)", true, true).is_err());
    }

    #[test]
    fn regex_results_keep_crlf_offsets_and_bound_long_previews() {
        let dir = tempfile::tempdir().unwrap();
        let content = format!("skip\r\n{}\r\n\r\n", "x".repeat(5000));
        fs::write(dir.path().join("sample"), &content).unwrap();
        let mut hits = Vec::new();
        scan(
            dir.path(),
            compile("^x+$|^$", true, true).unwrap(),
            None,
            &AtomicBool::new(false),
            |rows| hits.extend(rows),
        );
        assert_eq!(hits.len(), 2);
        assert!(hits[0].preview.len() < 120);
        let doc = Doc::new(content);
        assert_eq!(hits[0].locate(&doc).unwrap().bytes.len(), 5000);
        assert!(hits[1].locate(&doc).unwrap().bytes.is_empty());
    }

    #[test]
    fn searches_visible_and_hidden_text_but_skips_ignored_and_binary_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("src")).unwrap();
        fs::create_dir(root.join(".git")).unwrap();
        fs::write(root.join(".gitignore"), "ignored\n").unwrap();
        fs::write(root.join(".git/config"), "Hello").unwrap();
        fs::write(root.join("ignored"), "Hello").unwrap();
        fs::write(root.join("blob"), b"Hello\0data").unwrap();
        fs::write(root.join("src/a"), "one\r\n  日本語Hello there\r\n").unwrap();
        fs::write(root.join(".hidden"), "hello hello").unwrap();
        let hits = find(root, "Hello", false, None);
        assert_eq!(hits.len(), 2);
        let exact = find(root, "Hello", true, None);
        assert_eq!(exact.len(), 1);
        assert_eq!(exact[0].row, 1);
        assert_eq!(&exact[0].preview[exact[0].matched.clone()], "Hello");
        assert_eq!(find(root, "日本語", false, None).len(), 1);
    }

    #[test]
    fn unsaved_buffer_replaces_disk_and_stale_hits_do_not_jump() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file");
        fs::write(&path, "old").unwrap();
        let current = Some((path, "edited".into()));
        assert!(find(dir.path(), "old", false, current.clone()).is_empty());
        let hits = find(dir.path(), "edited", false, current);
        assert!(hits[0].locate(&Doc::new("old".into())).is_none());
    }

    #[test]
    fn large_result_sets_stop_at_the_limit_and_cancellation_stops_scanning() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("matches"), "foo\n".repeat(LIMIT + 100)).unwrap();
        assert_eq!(find(dir.path(), "foo", false, None).len(), LIMIT);
        let cancel = AtomicBool::new(false);
        let mut count = 0;
        scan(
            dir.path(),
            compile("foo", false, false).unwrap(),
            None,
            &cancel,
            |rows| {
                count += rows.len();
                cancel.store(true, Ordering::Relaxed);
            },
        );
        assert!(count > 0 && count <= 64);
    }

    fn frame(ctx: &Context, app: &mut App, events: Vec<Event>) -> FullOutput {
        ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1120., 740.))),
                events,
                ..Default::default()
            },
            |ctx| app.render(ctx),
        )
    }

    fn key(key: Key, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            modifiers,
            physical_key: None,
            pressed: true,
            repeat: false,
        }
    }

    #[test]
    fn invalid_paste_clears_results_and_does_not_start_a_search() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = Context::default();
        let mut app = initialize(&ctx, dir.path().to_owned(), Instant::now());
        app.project.show();
        frame(&ctx, &mut app, vec![]);
        frame(
            &ctx,
            &mut app,
            vec![
                Event::Paste("one\ntwo".to_string()),
                key(Key::Enter, Modifiers::NONE),
            ],
        );
        assert!(app.project.error.is_some());
        assert!(app.project.query.is_empty());
        assert!(app.project.task.is_none() && app.project.deadline.is_none());
        assert!(!app.project.submit);
    }

    #[test]
    fn ime_commit_does_not_open_a_result() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = Context::default();
        let mut app = initialize(&ctx, dir.path().to_owned(), Instant::now());
        app.project.show();
        frame(&ctx, &mut app, vec![]);
        frame(
            &ctx,
            &mut app,
            vec![
                Event::Ime(ImeEvent::Enabled),
                Event::Ime(ImeEvent::Preedit("に".into())),
            ],
        );
        frame(
            &ctx,
            &mut app,
            vec![
                Event::Ime(ImeEvent::Commit("日".into())),
                key(Key::Enter, Modifiers::NONE),
            ],
        );
        assert_eq!(app.project.query, "日");
        assert!(!app.project.submit);
    }

    #[test]
    fn shortcut_and_enter_select_the_unicode_match_far_below_the_fold() {
        let dir = tempfile::tempdir().unwrap();
        let prefix = "first\n".repeat(200) + "  日本語 ";
        fs::write(dir.path().join("source.rs"), format!("{prefix}needle\n")).unwrap();
        let ctx = Context::default();
        let mut app = initialize(&ctx, dir.path().to_path_buf(), Instant::now());
        frame(&ctx, &mut app, vec![]);
        frame(
            &ctx,
            &mut app,
            vec![key(Key::F, Modifiers::COMMAND | Modifiers::SHIFT)],
        );
        assert!(app.project.open);
        frame(&ctx, &mut app, vec![Event::Text("needle".into())]);
        assert_eq!(app.project.query, "needle");
        frame(&ctx, &mut app, vec![key(Key::Enter, Modifiers::NONE)]);
        for _ in 0..100 {
            frame(&ctx, &mut app, vec![]);
            if app.doc.is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        assert!(app.doc.is_some());
        for _ in 0..8 {
            frame(&ctx, &mut app, vec![]);
        }
        let out = frame(&ctx, &mut app, vec![]);
        let state = TextEdit::load_state(&ctx, Id::new(("file", app.version))).unwrap();
        let range = state.cursor.char_range().unwrap();
        assert_eq!(range.sorted()[0].index, prefix.chars().count());
        assert_eq!(range.sorted()[1].index, prefix.chars().count() + 6);
        assert!(out.shapes.iter().any(|s|matches!(&s.shape,Shape::Text(t) if t.galley.text()=="201" && s.clip_rect.contains(t.pos))));
        assert!(app.project.open);
        frame(&ctx, &mut app, vec![key(Key::Escape, Modifiers::NONE)]);
        assert!(!app.project.open);
    }
}
