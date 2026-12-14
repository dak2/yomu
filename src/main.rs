mod theme;
use theme::palette;
mod chat;
mod conversation;
#[cfg(target_os = "macos")]
mod desktop;
mod editor;
mod help;
mod preferences;
#[cfg(target_os = "macos")]
mod raster;
mod search;
mod split;
use chat::{Action, Chat, Draft, Session};
mod document;
mod terminal;
use document::{Doc, Source};
use egui::*;
use std::{
    path::{Path, PathBuf},
    sync::mpsc::{channel, Receiver},
    thread,
    time::Instant,
};
const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}
const CODE_SIZE: f32 = 16.;
fn code_font() -> FontId {
    FontId::monospace(CODE_SIZE)
}
fn ui_fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let dirs = home
        .into_iter()
        .flat_map(|home| {
            [
                home.join("Library/Fonts"),
                home.join(".local/share/fonts"),
                home.join(".local/share/fonts/BlexMono"),
                home.join(".local/share/fonts/NerdFonts"),
                home.join(".fonts"),
            ]
        })
        .chain(
            [
                "/Library/Fonts",
                "/usr/local/share/fonts",
                "/usr/share/fonts",
                "/usr/share/fonts/TTF",
                "/usr/share/fonts/truetype/nerd-fonts",
                "/usr/share/fonts/nerd-fonts",
            ]
            .map(PathBuf::from),
        );
    static BLEX: std::sync::OnceLock<Option<Vec<u8>>> = std::sync::OnceLock::new();
    if let Some(bytes) = BLEX
        .get_or_init(|| {
            dirs.filter_map(|dir| std::fs::read(dir.join("BlexMonoNerdFontMono-Regular.ttf")).ok())
                .next()
        })
        .as_ref()
    {
        fonts
            .font_data
            .insert("blex".into(), FontData::from_static(bytes).into());
        for family in fonts.families.values_mut() {
            family.insert(0, "blex".into());
        }
    }
    fonts
}
#[cfg(target_os = "macos")]
fn japanese_font() -> Option<FontData> {
    static FONT: std::sync::OnceLock<Option<memmap2::Mmap>> = std::sync::OnceLock::new();
    let bytes = FONT
        .get_or_init(|| {
            let file =
                std::fs::File::open("/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc").ok()?;
            unsafe { memmap2::Mmap::map(&file) }.ok()
        })
        .as_ref()?;
    Some(FontData::from_static(bytes))
}
#[cfg(not(target_os = "macos"))]
fn japanese_font() -> Option<FontData> {
    static FONT: std::sync::OnceLock<Option<Vec<u8>>> = std::sync::OnceLock::new();
    let bytes = FONT
        .get_or_init(|| {
            [
                "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
                "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            ]
            .into_iter()
            .find_map(|path| std::fs::read(path).ok())
        })
        .as_ref()?;
    Some(FontData::from_static(bytes))
}
fn add_japanese(fonts: &mut FontDefinitions) {
    if let Some(mut japanese) = japanese_font() {
        let align_blex = cfg!(target_os = "macos") && fonts.font_data.contains_key("blex");
        if align_blex {
            japanese.tweak.baseline_offset_factor = 0.25;
        }
        fonts.font_data.insert("jp".into(), japanese.into());
        for family in fonts.families.values_mut() {
            if align_blex {
                family.insert(1, "jp".into())
            } else {
                family.push("jp".into())
            }
        }
        let mut inline = fonts.families[&FontFamily::Proportional].clone();
        inline.retain(|f| f != "jp");
        inline.insert(usize::from(align_blex), "jp".into());
        fonts.families.insert(chat::inline_family(), inline);
    }
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let start = Instant::now();
    let mut args = std::env::args_os().skip(1).peekable();
    if args.peek().is_some_and(|s| s == "--version") {
        println!("yomu {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if args.peek().is_some_and(|s| s == "--list-agents") {
        let mut agents = chat::Agents::default();
        agents.detect();
        for (session, path) in agents.list() {
            println!("{}\t{}", session.label(), path.display())
        }
        return Ok(());
    }
    let bench = args.peek().is_some_and(|s| s == "--bench");
    if bench {
        args.next();
    }
    let path = args
        .next()
        .map(PathBuf::from)
        .or_else(|| {
            if bench {
                None
            } else {
                preferences::path("last-folder").and_then(|p| preferences::restore(&p))
            }
        })
        .or_else(|| {
            std::env::current_dir()
                .ok()
                .filter(|p| p.parent().is_some())
        })
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .unwrap_or_default();
    if bench {
        let ctx = Context::default();
        let mut app = initialize(&ctx, path, start);
        if let Some(rx) = app.pending.take() {
            let doc = rx.recv().unwrap();
            app.needs_font |= !doc.text.is_ascii();
            app.doc = Some(doc);
        }
        let result = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1120., 740.))),
                ..Default::default()
            },
            |ctx| app.render(ctx),
        );
        let meshes = ctx.tessellate(result.shapes, result.pixels_per_point);
        eprintln!(
            "CPU only: {:?} ({} primitives)",
            start.elapsed(),
            meshes.len()
        );
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    return desktop::run(path, start);
    #[cfg(not(target_os = "macos"))]
    {
        let opts = eframe::NativeOptions {
            viewport: ViewportBuilder::default()
                .with_inner_size([1120., 740.])
                .with_min_inner_size([640., 400.])
                .with_icon(eframe::icon_data::from_png_bytes(include_bytes!(
                    "../assets/yomu-128.png"
                ))?)
                .with_drag_and_drop(true),
            ..Default::default()
        };
        eframe::run_native(
            "Yomu",
            opts,
            Box::new(move |cc| {
                let ctx = &cc.egui_ctx;
                let app = desktop_app(ctx, path, start);
                Ok(Box::new(app))
            }),
        )?;
        Ok(())
    }
}
fn name(p: &Path) -> String {
    p.file_name()
        .unwrap_or(p.as_os_str())
        .to_string_lossy()
        .into_owned()
}
fn panel(fill: Color32) -> Frame {
    Frame::new().fill(fill).inner_margin(8)
}
fn tab(ui: &mut Ui, label: &str, on: bool) -> bool {
    ui.add(
        Button::new(
            RichText::new(label)
                .color(if on { palette().accent } else { palette().text })
                .size(13.),
        )
        .fill(if on {
            palette().selection
        } else {
            Color32::TRANSPARENT
        }),
    )
    .clicked()
}
fn tool(ui: &mut Ui, label: &str, active: bool) -> bool {
    tab_controls(ui, label, active, false).0
}
fn tab_controls(ui: &mut Ui, label: &str, active: bool, closable: bool) -> (bool, bool) {
    let font = FontId::proportional(13.);
    let color = if active {
        palette().accent
    } else {
        palette().muted
    };
    let text = ui.painter().layout_no_wrap(label.into(), font, color);
    let padding = if closable { 36. } else { 24. };
    let (r, slot) = ui.allocate_exact_size(vec2(text.size().x + padding, 27.), Sense::hover());
    let split = if closable { r.right() - 22. } else { r.right() };
    let response = ui.interact(r.with_max_x(split), slot.id.with("select"), Sense::click());
    let p = ui.painter();
    if response.hovered() {
        p.rect_filled(r, 4., palette().hover);
    }
    if active {
        p.hline(
            r.shrink(9.).x_range(),
            r.bottom() + 3.,
            Stroke::new(2_f32, palette().accent),
        );
    }
    p.galley_with_override_text_color(
        r.left_center() + vec2(12., -text.size().y * 0.5),
        text,
        if response.hovered() && !active {
            palette().text
        } else {
            color
        },
    );
    let close = closable && {
        let hit = r.with_min_x(split);
        let button = ui.interact(hit, slot.id.with("close"), Sense::click());
        let p = ui.painter();
        if button.hovered() {
            p.rect_filled(
                Rect::from_center_size(hit.center(), vec2(19., 19.)),
                4.,
                palette().selection,
            );
        }
        p.text(
            hit.center(),
            Align2::CENTER_CENTER,
            "×",
            FontId::proportional(15.),
            if button.hovered() {
                palette().text
            } else {
                color
            },
        );
        button
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(format!("Close {label}"))
            .clicked()
    };
    (
        response.on_hover_cursor(CursorIcon::PointingHand).clicked(),
        close,
    )
}
fn terminal_button(ui: &mut Ui, active: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(40., 27.), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, "Terminal"));
    let p = ui.painter();
    let center = rect.center();
    if response.hovered() || active {
        p.rect_filled(rect, 4., palette().hover);
    }
    let stroke = Stroke::new(
        1.5_f32,
        if active {
            palette().accent
        } else if response.hovered() {
            palette().text
        } else {
            palette().muted
        },
    );
    p.rect_stroke(
        Rect::from_center_size(center, vec2(20., 16.)),
        3.,
        stroke,
        StrokeKind::Inside,
    );
    p.line_segment([center + vec2(-5., -3.), center + vec2(-2., 0.)], stroke);
    p.line_segment([center + vec2(-2., 0.), center + vec2(-5., 3.)], stroke);
    p.line_segment([center + vec2(0., 3.), center + vec2(5., 3.)], stroke);
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(if cfg!(target_os = "macos") {
            "Terminal  ⌘ J"
        } else {
            "Terminal  Ctrl + `"
        })
        .clicked()
}
struct Entry {
    path: PathBuf,
    depth: usize,
    dir: bool,
    expanded: bool,
}
fn entries(path: &Path, depth: usize) -> Vec<Entry> {
    let mut items: Vec<_> = std::fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name() != ".git")
        .map(|e| Entry {
            dir: e.file_type().is_ok_and(|t| t.is_dir()),
            path: e.path(),
            depth,
            expanded: false,
        })
        .collect();
    items.sort_by(|a, b| b.dir.cmp(&a.dir).then(a.path.cmp(&b.path)));
    items
}
enum Navigate {
    Load(Source),
    Jump(search::Hit),
    Open(PathBuf),
    Close,
}
#[derive(Default)]
struct App {
    theme: theme::Theme,
    help: Option<help::Page>,
    divider: split::View,
    diff: Option<split::Pane>,
    confirm: Option<Navigate>,
    closing: bool,
    root: PathBuf,
    last_folder: Option<PathBuf>,
    tree: Vec<Entry>,
    source: Option<Source>,
    doc: Option<Doc>,
    pending: Option<Receiver<Doc>>,
    version: u64,
    sessions: [Option<terminal::Shell>; Session::AGENTS.len() + 1],
    selected: Session,
    shells: Vec<(usize, terminal::Shell)>,
    selected_shell: Option<usize>,
    close_shell: Option<usize>,
    chat: Chat,
    term: bool,
    active: bool,
    error: String,
    search: bool,
    project: search::Search,
    jump: Option<search::Hit>,
    query: String,
    files: Vec<PathBuf>,
    index: Option<Receiver<Vec<PathBuf>>>,
    focus: bool,
    start: Option<Instant>,
    font_loaded: bool,
    needs_font: bool,
    folder: Option<String>,
    show_tree: bool,
}
impl App {
    fn dirty(&self) -> bool {
        self.doc.as_ref().is_some_and(Doc::dirty)
    }
    fn save(&mut self, ctx: &Context) -> bool {
        let Some(doc) = &mut self.doc else {
            return false;
        };
        let Some(buffer) = &mut doc.buffer else {
            return false;
        };
        match buffer.save(&doc.text) {
            Ok(()) => {
                if self.error.starts_with("Save failed:") {
                    self.error.clear();
                }
                if self.diff.as_ref().is_some_and(|d| !d.staged) {
                    self.load_diff(ctx, false);
                }
                true
            }
            Err(err) => {
                self.error = format!("Save failed: {err}");
                false
            }
        }
    }
    fn guard(&mut self, action: Navigate) {
        self.active = false;
        self.search = false;
        self.folder = None;
        self.confirm = Some(action)
    }
    fn confirm_navigation(&mut self, ctx: &Context) {
        let Some(next) = self.confirm.take() else {
            return;
        };
        let title = match &self.source {
            Some(Source::File(path)) => name(path),
            _ => String::new(),
        };
        let result = Modal::new(Id::new("save-before-leaving")).show(ctx, |ui| {
            ui.set_width(340.);
            ui.heading("Save changes?");
            ui.add_space(10.);
            ui.label(format!(
                "Unsaved edits to {title} will be lost if you discard them."
            ));
            ui.add_space(16.);
            ui.horizontal(|ui| {
                if ui.button("Cancel").clicked() {
                    return Some(false);
                }
                if ui.button("Discard").clicked() {
                    return Some(true);
                }
                if tab(ui, "Save", true) {
                    return Some(self.save(ctx));
                }
                None
            })
            .inner
        });
        match result.inner {
            Some(true) => {
                self.doc = None;
                match next {
                    Navigate::Open(path) => self.open(ctx, path),
                    Navigate::Jump(hit) => self.jump_to(ctx, hit),
                    Navigate::Load(source) => self.load(ctx, source),
                    Navigate::Close => {
                        self.closing = true;
                        ctx.send_viewport_cmd(ViewportCommand::Close)
                    }
                }
            }
            Some(false) => {}
            None if !result.should_close() => self.confirm = Some(next),
            None => {}
        }
    }
    fn open(&mut self, ctx: &Context, path: PathBuf) {
        let Ok(path) = path.canonicalize() else {
            self.error = "Path unavailable".into();
            return;
        };
        let file = path.is_file();
        let root = if file {
            path.parent().unwrap().to_owned()
        } else {
            path.clone()
        };
        if self.root != root {
            self.error.clear();
            for slot in &mut self.sessions {
                if slot.as_mut().is_some_and(|s| s.exited()) {
                    *slot = None
                }
            }
            self.shells.retain_mut(|(_, shell)| !shell.exited());
            if self
                .selected_shell
                .is_some_and(|id| !self.shells.iter().any(|s| s.0 == id))
            {
                self.selected_shell = None;
            }
            if !self.shells.is_empty() || self.sessions.iter().any(Option::is_some) {
                self.error = "Exit active terminal sessions before switching projects.".into();
                return;
            }
            if self.dirty() {
                self.guard(Navigate::Open(path));
                return;
            }
            self.term = false;
            self.selected = Session::Shell;
            self.chat.draft = None;
            self.chat.threads.clear();
            self.diff = None;
            self.project = Default::default();
            self.jump = None;
            self.root = root;
            if let Some(pref) = &self.last_folder {
                if let Err(err) = preferences::remember(pref, &self.root) {
                    self.error = format!("Could not remember folder: {err}");
                }
            }
            self.reload_tree();
            self.show_tree = true;
            self.source = None;
            self.doc = None;
            self.pending = None;
            self.files.clear();
            self.index = None;
            self.search = false;
        }
        if file {
            self.load(ctx, Source::File(path))
        }
    }
    fn close_diff(&mut self) {
        self.diff = None;
        if self.chat.draft.as_ref().is_some_and(|d| d.is_diff) {
            self.chat.draft = None;
        }
    }
    fn load_diff(&mut self, ctx: &Context, staged: bool) {
        if self.diff.as_ref().is_none_or(|d| d.staged != staged) {
            self.close_diff();
            self.diff = Some(split::Pane::new(staged));
        }
        let pending = self.read_async(ctx, Source::Diff(staged));
        self.diff.as_mut().unwrap().pending = Some(pending);
    }
    fn jump_to(&mut self, ctx: &Context, hit: search::Hit) {
        let source = Source::File((*hit.path).clone());
        if self.source.as_ref() == Some(&source) && self.pending.is_none() && self.doc.is_some() {
            self.active = false;
            self.jump = Some(hit);
            self.reveal_match();
        } else if self.dirty() {
            self.guard(Navigate::Jump(hit));
        } else {
            self.load(ctx, source);
            self.jump = Some(hit);
        }
        ctx.request_repaint();
    }
    fn reveal_match(&mut self) {
        if let (Some(hit), Some(doc)) = (self.jump.take(), self.doc.as_mut()) {
            doc.jump = hit.locate(doc);
            if doc.jump.is_none() {
                self.error = "The match changed. Search again to refresh results.".into();
            }
        }
    }
    fn load(&mut self, ctx: &Context, source: Source) {
        if let Source::Diff(staged) = source {
            self.load_diff(ctx, staged);
            return;
        }
        if self.dirty() {
            self.guard(Navigate::Load(source));
            return;
        }
        self.jump = None;
        self.version += 1;

        self.active = false;
        self.search = false;
        self.error.clear();
        if self.source.as_ref() != Some(&source) {
            if self.chat.draft.as_ref().is_some_and(|d| !d.is_diff) {
                self.chat.draft = None;
            }
            self.doc = None;
        }
        self.source = Some(source.clone());
        self.pending = Some(self.read_async(ctx, source));
    }
    fn read_async(&self, ctx: &Context, source: Source) -> Receiver<Doc> {
        let (tx, rx) = channel();
        let root = self.root.clone();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let doc = Doc::read(&root, &source).unwrap_or_else(|e| Doc::new(e.to_string()));
            let _ = tx.send(doc);
            ctx.request_repaint();
        });
        rx
    }
    fn find(&mut self, ctx: &Context) {
        self.search = true;
        self.focus = true;
        self.query.clear();
        self.active = false;
        let root = self.root.clone();
        let ctx = ctx.clone();
        let (tx, rx) = channel();
        self.index = Some(rx);
        thread::spawn(move || {
            let files = ignore::WalkBuilder::new(&root)
                .hidden(false)
                .filter_entry(|e| e.file_name() != ".git")
                .build()
                .flatten()
                .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
                .map(|e| e.into_path())
                .take(100000)
                .collect();
            let _ = tx.send(files);
            ctx.request_repaint();
        });
    }
    fn reload_tree(&mut self) {
        self.tree = entries(&self.root, 0);
        self.needs_font |= self
            .tree
            .iter()
            .any(|e| !e.path.as_os_str().as_encoded_bytes().is_ascii());
    }
    fn tree(&mut self, ui: &mut Ui) {
        ui.add_space(6.);
        let mut action = None;
        ScrollArea::both().show_rows(ui, 25., self.tree.len(), |ui, rows| {
            for i in rows {
                let e = &self.tree[i];
                let selected = matches!(&self.source,Some(Source::File(p)) if *p==e.path);
                let prefix = if !e.dir {
                    "    "
                } else if e.expanded {
                    "⌄  "
                } else {
                    "›  "
                };
                let label = format!("{}{prefix}{}", "   ".repeat(e.depth), name(&e.path));
                let color = if selected {
                    palette().accent
                } else if e.dir {
                    palette().text
                } else {
                    palette().muted
                };
                let (rect, response) = ui
                    .allocate_exact_size(vec2(ui.available_width().max(100.), 25.), Sense::click());
                if selected || response.hovered() {
                    ui.painter().rect_filled(
                        rect,
                        4.,
                        if selected {
                            palette().selection
                        } else {
                            palette().hover
                        },
                    );
                }
                ui.painter().text(
                    rect.left_center() + vec2(6., 0.),
                    Align2::LEFT_CENTER,
                    label,
                    FontId::proportional(13.),
                    color,
                );
                if response
                    .on_hover_text(
                        e.path
                            .strip_prefix(&self.root)
                            .unwrap_or(&e.path)
                            .display()
                            .to_string(),
                    )
                    .clicked()
                {
                    action = Some(i)
                }
            }
        });
        if let Some(i) = action {
            let e = &self.tree[i];
            if !e.dir {
                self.load(ui.ctx(), Source::File(e.path.clone()));
                return;
            }
            if e.expanded {
                let n = self.tree[i + 1..]
                    .iter()
                    .take_while(|item| item.depth > e.depth)
                    .count();
                self.tree.drain(i + 1..i + 1 + n);
            } else {
                let children = entries(&e.path, e.depth + 1);
                self.needs_font |= children
                    .iter()
                    .any(|e| !e.path.as_os_str().as_encoded_bytes().is_ascii());
                self.tree.splice(i + 1..i + 1, children);
            }
            self.tree[i].expanded = !self.tree[i].expanded;
        }
    }
    fn select_session(
        &mut self,
        ctx: &Context,
        session: Session,
        prompt: Option<&str>,
    ) -> Result<(), String> {
        let slot = &mut self.sessions[session as usize];
        if slot.as_mut().is_none_or(|s| s.exited()) {
            let shell = match session {
                Session::Shell => {
                    if prompt.is_some() {
                        return Err("Select an agent".into());
                    }
                    terminal::Shell::start(&self.root, ctx.clone()).map_err(|e| e.to_string())?
                }
                _ => {
                    let path = self
                        .chat
                        .agents
                        .path(session)
                        .ok_or("Agent unavailable. Reload to check installed agents.")?;
                    terminal::Shell::agent(&self.root, ctx.clone(), session, path, prompt)?
                }
            };
            *slot = Some(shell)
        } else if let Some(text) = prompt {
            self.selected_shell = None;
            self.selected = session;
            self.term = true;
            slot.as_mut().unwrap().instruct(text)?;
        }
        self.selected_shell = None;
        self.selected = session;
        if session != Session::Shell {
            self.chat.target = Some(session);
        }
        self.error.clear();
        self.term = true;
        self.active = true;
        self.search = false;
        ctx.request_repaint();
        Ok(())
    }
    fn current_shell(&mut self) -> Option<&mut terminal::Shell> {
        match self.selected_shell {
            Some(id) => self.shells.iter_mut().find(|s| s.0 == id).map(|s| &mut s.1),
            None => self.sessions[self.selected as usize].as_mut(),
        }
    }
    fn add_shell(&mut self, ctx: &Context) {
        match terminal::Shell::start(&self.root, ctx.clone()) {
            Ok(shell) => {
                let id = self.shells.last().map_or(2, |s| s.0 + 1);
                self.shells.push((id, shell));
                self.selected_shell = Some(id);
                self.active = true;
                self.term = true;
                ctx.request_repaint();
            }
            Err(err) => self.error = err.to_string(),
        }
    }
    fn confirm_shell_close(&mut self, ctx: &Context) {
        let Some(id) = self.close_shell.take() else {
            return;
        };
        let Some(index) = self.shells.iter().position(|s| s.0 == id) else {
            return;
        };
        if !self.shells[index].1.exited() {
            let dialog = Modal::new(Id::new("close-shell")).show(ctx, |ui| {
                ui.heading(format!("Close Shell {id}?"));
                ui.label("This will stop the shell and may interrupt running commands.");
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        Some(false)
                    } else if ui.button("Close").clicked() {
                        Some(true)
                    } else {
                        None
                    }
                })
                .inner
            });
            match dialog.inner {
                Some(true) => {}
                None if !dialog.should_close() => {
                    self.close_shell = Some(id);
                    return;
                }
                _ => return,
            }
        }
        self.shells.remove(index);
        if self.selected_shell == Some(id) {
            self.selected_shell = self.shells.last().map(|s| s.0);
            self.term = self.current_shell().is_some();
        }
        ctx.request_repaint();
    }
    fn toggle(&mut self, ctx: &Context) {
        if self.term {
            self.term = false;
            self.active = false;
        } else if self.selected_shell.is_some() {
            self.term = true;
            self.active = true;
        } else if let Err(e) = self.select_session(ctx, self.selected, None) {
            self.error = e;
        }
    }
    fn handle_chat(&mut self, ctx: &Context, action: Action) {
        self.pane_chat(ctx, action, false)
    }
    fn pane_chat(&mut self, ctx: &Context, action: Action, diff: bool) {
        match action {
            Action::None => return,
            Action::Cancel => self.chat.draft = None,

            Action::Open(row) => {
                self.active = false;
                let (source, doc) = if diff {
                    let Some(pane) = &self.diff else { return };
                    (Some(Source::Diff(pane.staged)), &pane.doc)
                } else {
                    (self.source.clone(), &self.doc)
                };
                if let (Some(source), Some(doc)) = (&source, doc) {
                    self.chat.detect();
                    let mut draft = Draft::new(&self.root, source, doc, row);
                    draft.has_thread = self.chat.threads.count(&draft.location) > 0;
                    self.chat.draft = Some(draft);
                }
            }
            Action::Send => {
                let doc = if diff {
                    self.diff.as_ref().and_then(|p| p.doc.as_ref())
                } else {
                    self.doc.as_ref()
                };
                let (Some(draft), Some(doc)) = (&self.chat.draft, doc) else {
                    return;
                };
                if draft.text.trim().is_empty() {
                    return;
                }
                let prompt = draft.prompt(doc);
                let Some(target) = self.chat.target else {
                    return;
                };
                match self.select_session(ctx, target, Some(&prompt)) {
                    Ok(()) => {
                        self.active = false;
                        self.chat.sent(target)
                    }
                    Err(e) => {
                        self.error = e;
                        self.active = false;
                        self.chat.draft.as_mut().unwrap().focus = true;
                    }
                }
            }
        }
        ctx.request_repaint();
    }
    fn dialogs(&mut self, ctx: &Context) {
        if let Some(mut path) = self.folder.take() {
            let mut ok = false;
            let mut open = true;
            Window::new("Open folder").open(&mut open).show(ctx, |ui| {
                let r = ui.add(TextEdit::singleline(&mut path).desired_width(420.));
                r.request_focus();
                ok = ui.button("Open").clicked() || ui.input(|i| i.key_pressed(Key::Enter));
            });
            if ok {
                self.open(ctx, path.into())
            } else if open {
                self.folder = Some(path)
            }
        }
        if !self.search {
            return;
        }
        let mut chosen = None;
        let mut open = true;
        Window::new("Find file")
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_TOP, [0., 68.])
            .open(&mut open)
            .show(ctx, |ui| {
                let r = ui.add(
                    TextEdit::singleline(&mut self.query)
                        .hint_text("Filter by path")
                        .desired_width(480.),
                );
                if self.focus {
                    r.request_focus();
                    self.focus = false
                }
                if self.index.is_some() {
                    ui.label("Scanning…");
                }
                let q = self.query.to_lowercase();
                let mut first = true;
                for file in &self.files {
                    let path = file
                        .strip_prefix(&self.root)
                        .unwrap_or(file)
                        .to_string_lossy();
                    if !path.to_lowercase().contains(&q) {
                        continue;
                    }
                    if tab(ui, &path, first) || first && ui.input(|i| i.key_pressed(Key::Enter)) {
                        chosen = Some(file.clone())
                    }
                    first = false;
                    if ui.min_rect().height() > ctx.screen_rect().height() * 0.55 {
                        break;
                    }
                }
            });
        self.search = open;
        if let Some(p) = chosen {
            self.load(ctx, Source::File(p))
        }
    }
}
impl App {
    fn raw_input_hook(&mut self, ctx: &Context, input: &mut RawInput) {
        input.max_texture_side = Some(2048);
        if self.term && self.help.is_none() {
            if let Some(shell) = self.current_shell() {
                shell.route_scroll(ctx, input)
            }
        }
    }
}
#[cfg(not(target_os = "macos"))]
impl eframe::App for App {
    fn raw_input_hook(&mut self, ctx: &Context, input: &mut RawInput) {
        App::raw_input_hook(self, ctx, input);
    }
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.render(ctx)
    }
}
impl App {
    fn render(&mut self, ctx: &Context) {
        let current = self.theme;
        current.scope(|| self.render_workspace(ctx));
        if self.theme != current {
            self.theme.apply(ctx);
            if let Some(path) = preferences::path("theme") {
                if let Err(err) = preferences::save(&path, self.theme.name()) {
                    self.error = format!("Could not save theme: {err}");
                }
            }
            ctx.request_repaint();
        }
    }
    fn render_workspace(&mut self, ctx: &Context) {
        if ctx.input(|i| i.viewport().close_requested()) && !self.closing && self.dirty() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.guard(Navigate::Close)
        }

        self.chat.threads.update(ctx, &mut self.sessions);
        if let Some(pane) = &mut self.diff {
            if let Some(doc) = pane.pending.as_ref().and_then(|r| r.try_recv().ok()) {
                self.needs_font |= !doc.text.is_ascii();
                if let Some(d) = self.chat.draft.as_ref().filter(|d| d.is_diff) {
                    if d.row >= doc.lines.len()
                        || pane
                            .doc
                            .as_ref()
                            .is_none_or(|old| old.line(d.row) != doc.line(d.row))
                        || d.location
                            != Draft::new(&self.root, &Source::Diff(pane.staged), &doc, d.row)
                                .location
                    {
                        self.chat.draft = None;
                    }
                }
                pane.doc = Some(doc);
                pane.pending = None;
            }
        }
        if let Some(doc) = self.pending.as_ref().and_then(|r| r.try_recv().ok()) {
            if let Some(d) = self.chat.draft.as_ref().filter(|d| !d.is_diff) {
                if d.row >= doc.lines.len()
                    || self
                        .doc
                        .as_ref()
                        .is_none_or(|old| old.line(d.row) != doc.line(d.row))
                {
                    self.chat.draft = None
                }
            }
            self.needs_font |= !doc.text.is_ascii();
            self.doc = Some(doc);
            self.pending = None;
            self.reveal_match();
        }
        if let Some(files) = self.index.as_ref().and_then(|r| r.try_recv().ok()) {
            self.files = files;
            self.index = None
        }
        if !self.font_loaded
            && (self.help.is_some()
                || self.needs_font
                || self.doc.as_ref().is_some_and(|d| d.buffer.is_some())
                    && ctx.input(|i| {
                        i.events
                            .iter()
                            .any(|e| matches!(e, Event::Ime(_) | Event::Paste(_) | Event::Text(_)))
                    })
                || self.chat.draft.is_some()
                || self.term
                || self.project.open
                || self.search
                || self.folder.is_some())
        {
            self.font_loaded = true;
            let mut fonts = ui_fonts();
            add_japanese(&mut fonts);
            ctx.set_fonts(fonts);
            ctx.request_repaint();
        }
        let toggle_help = self.confirm.is_none()
            && self.close_shell.is_none()
            && !self.search
            && self.folder.is_none()
            && (!self.active || self.help.is_some())
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F1));
        if let Some(mut page) = self.help.take() {
            let close = page.draw(ctx);
            if close
                || toggle_help
                || (self.confirm.is_none()
                    && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)))
            {
                page.restore(ctx, self);
            } else {
                self.help = Some(page);
            }
        } else if toggle_help {
            let mut page = help::Page::open(ctx, self.active);
            page.draw(ctx);
            self.help = Some(page);
            ctx.request_repaint();
        } else {
            self.workspace(ctx);
        }
        self.confirm_shell_close(ctx);
        if self.confirm.is_none()
            && self
                .doc
                .as_ref()
                .and_then(|doc| doc.buffer.as_ref())
                .is_some_and(|buffer| buffer.save_due(ctx))
        {
            self.save(ctx);
            ctx.request_repaint();
        }
        self.confirm_navigation(ctx);
        if self.pending.is_none() {
            if let Some(start) = self.start.take() {
                eprintln!("Yomu: first UI prepared in {:?}", start.elapsed());
            }
        }
    }
    fn workspace(&mut self, ctx: &Context) {
        if let Some(p) = ctx.input(|i| i.raw.dropped_files.first().and_then(|f| f.path.clone())) {
            self.open(ctx, p)
        }
        if !self.search
            && self.folder.is_none()
            && ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::J))
        {
            if self.term && self.active && self.chat.draft.is_some() {
                self.active = false;
                if let Some(draft) = self.chat.draft.as_mut() {
                    draft.focus = true
                }
            } else if !self.term {
                self.toggle(ctx)
            } else {
                self.active = true;
                if let Some(draft) = self.chat.draft.as_mut() {
                    draft.focus = false
                }
            }
        }
        let allow_shortcuts = cfg!(target_os = "macos") || !self.active;
        let shortcut =
            |k| allow_shortcuts && ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, k));
        if self.confirm.is_none() && self.dirty() && shortcut(Key::S) {
            self.save(ctx);
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            if self.project.open
                && !self.search
                && self.folder.is_none()
                && !self.active
                && self.confirm.is_none()
            {
                self.project.close();
            } else if !self.search && self.folder.is_none() && !self.active {
                self.chat.draft = None;
            }
            self.search = false;
            self.folder = None
        }
        TopBottomPanel::top("tools")
            .frame(panel(palette().panel))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(2.);
                    if tool(ui, "Files", self.show_tree && !self.project.open) || shortcut(Key::B) {
                        self.show_tree = self.project.open || !self.show_tree;
                        self.project.close();
                    }
                    let clicked = search::button(ui, self.project.open);
                    if self.confirm.is_none()
                        && self.close_shell.is_none()
                        && self.folder.is_none()
                        && (clicked
                            || ctx.input_mut(|i| {
                                i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::F)
                            }))
                    {
                        if clicked && self.project.open {
                            self.project.close();
                        } else {
                            self.search = false;
                            self.active = false;
                            if let Some(d) = self.chat.draft.as_mut() {
                                d.focus = false;
                            }
                            self.project.show();
                        }
                    }
                    if shortcut(Key::O) {
                        self.active = false;
                        #[cfg(target_os = "macos")]
                        if let Some(p) = rfd::FileDialog::new()
                            .set_directory(&self.root)
                            .pick_folder()
                        {
                            self.open(ctx, p)
                        }
                        #[cfg(not(target_os = "macos"))]
                        {
                            self.folder = Some(self.root.display().to_string())
                        }
                    }
                    if shortcut(Key::P) {
                        self.find(ctx)
                    }
                    for (label, staged) in [("Diff", false), ("Staged", true)] {
                        let open = self.diff.as_ref().is_some_and(|p| p.staged == staged);
                        if tool(ui, label, open) {
                            if open {
                                self.close_diff()
                            } else {
                                self.load(ctx, Source::Diff(staged))
                            }
                        }
                    }
                    if shortcut(Key::R) {
                        if let Some(pane) = &self.diff {
                            self.load_diff(ctx, pane.staged);
                        }
                        if self.diff.is_none() || !self.dirty() {
                            if let Some(s) = self.source.clone() {
                                self.load(ctx, s)
                            }
                        }
                        if self.chat.agents.scanned() {
                            self.chat.rescan();
                        }
                        self.reload_tree()
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if help::button(ui) && self.confirm.is_none() && self.close_shell.is_none()
                        {
                            self.help = Some(help::Page::open(ctx, self.active));
                            ctx.request_repaint();
                        }
                        if terminal_button(ui, self.term)
                            || (cfg!(target_os = "macos")
                                && self.confirm.is_none()
                                && self.close_shell.is_none()
                                && !self.search
                                && self.folder.is_none()
                                && shortcut(Key::J))
                            || ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Backtick))
                        {
                            self.toggle(ctx)
                        }
                        self.theme.menu(ui);
                    });
                });
            });
        if !self.error.is_empty() {
            TopBottomPanel::bottom("error")
                .frame(panel(palette().panel))
                .show(ctx, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.colored_label(palette().red, &self.error);
                        if ui.small_button("Dismiss").clicked() {
                            self.error.clear()
                        }
                    });
                });
        }
        if self.project.open {
            let hit = SidePanel::left("project-search")
                .default_width(320.)
                .width_range(210.0..=(ctx.available_rect().width() * 0.55).max(210.))
                .frame(panel(palette().panel))
                .show(ctx, |ui| {
                    self.project
                        .draw(ui, &self.root, self.source.as_ref(), self.doc.as_ref())
                })
                .inner;
            if let Some(hit) = hit {
                self.jump_to(ctx, hit);
            }
        } else if self.show_tree {
            SidePanel::left("tree")
                .default_width(220.)
                .width_range(130.0..=450.)
                .frame(panel(palette().panel))
                .show(ctx, |ui| self.tree(ui));
        }
        if self.term {
            TopBottomPanel::bottom("shell")
                .resizable(true)
                .default_height(300.)
                .max_height(if self.chat.draft.is_some() {
                    (ctx.available_rect().height() - 315.).max(100.)
                } else {
                    f32::INFINITY
                })
                .min_height(100.)
                .frame(panel(palette().bg))
                .show(ctx, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for session in std::iter::once(Session::Shell).chain(Session::AGENTS) {
                            if session != Session::Shell
                                && self.sessions[session as usize].is_none()
                            {
                                continue;
                            }
                            if tool(
                                ui,
                                session.label(),
                                self.selected_shell.is_none() && session == self.selected,
                            ) {
                                if let Err(e) = self.select_session(ctx, session, None) {
                                    self.error = e
                                }
                            }
                        }
                        for (id, shell) in &mut self.shells {
                            let (select, close) = tab_controls(
                                ui,
                                &format!("Shell {id}"),
                                self.selected_shell == Some(*id),
                                true,
                            );
                            if select {
                                self.selected_shell = Some(*id);
                                self.active = true;
                                if shell.exited() {
                                    match terminal::Shell::start(&self.root, ctx.clone()) {
                                        Ok(new_shell) => *shell = new_shell,
                                        Err(err) => self.error = err.to_string(),
                                    }
                                }
                            }
                            if close {
                                self.active = false;
                                self.close_shell = Some(*id);
                            }
                        }
                        ui.add_space(5.);
                        if ui
                            .add_sized(
                                [28., 24.],
                                Button::new(RichText::new("+").size(17.).color(palette().accent))
                                    .frame(false),
                            )
                            .on_hover_text("New terminal")
                            .clicked()
                        {
                            self.add_shell(ctx)
                        }
                        if self.active {
                            ui.label(RichText::new("●").color(palette().accent).size(10.))
                                .on_hover_text("Terminal has keyboard focus");
                        }
                    });
                    ui.add_space(6.);
                    let mut active = self.active;
                    if let Some(shell) = self.current_shell() {
                        if shell.ended {
                            active = false;
                            ui.label("Session ended. Click its tab to restart.");
                        }
                        shell.draw(ui, &mut active)
                    }
                    self.active = active;
                });
        }
        CentralPanel::default()
            .frame(Frame::new().fill(palette().bg))
            .show(ctx, |ui| {
                let area = ui.available_rect_before_wrap();
                let (left, right) = if self.source.is_some() && self.diff.is_some() {
                    self.divider.workspace(ui, area)
                } else {
                    (area, area)
                };
                if let Some(source) = self.source.clone() {
                    let mut editor = pane_ui(ui, "editor", left);
                    let title = match &source {
                        Source::File(path) => path
                            .strip_prefix(&self.root)
                            .unwrap_or(path)
                            .display()
                            .to_string(),
                        Source::Diff(_) => unreachable!(),
                    };
                    let title = if self.dirty() {
                        format!("● {title}")
                    } else {
                        title
                    };
                    pane_header(&mut editor, &title, self.pending.is_some(), false);
                    if let Some(doc) = &mut self.doc {
                        if self.pending.is_none() {
                            let action = document::draw(
                                &mut editor,
                                doc,
                                &source,
                                self.version,
                                &mut self.chat,
                                &mut self.divider,
                            );
                            self.handle_chat(ctx, action)
                        }
                    }
                }
                if let Some(pane) = &mut self.diff {
                    let mut changes = pane_ui(ui, "changes", right);
                    let title = if pane.staged {
                        "Staged changes"
                    } else {
                        "Working tree changes"
                    };
                    if pane_header(&mut changes, title, pane.pending.is_some(), true) {
                        self.close_diff();
                    } else if let Some(doc) = &mut pane.doc {
                        let action = document::draw(
                            &mut changes,
                            doc,
                            &Source::Diff(pane.staged),
                            u64::from(pane.staged),
                            &mut self.chat,
                            &mut pane.view,
                        );
                        self.pane_chat(ctx, action, true);
                    }
                } else if self.source.is_none() {
                    ui.vertical_centered(|ui| {
                        ui.add_space(ui.available_height() * 0.34);
                        ui.label(
                            RichText::new("Yomu")
                                .size(38.)
                                .color(palette().accent)
                                .strong(),
                        );
                        ui.add_space(12.);
                        ui.label(
                            RichText::new("AI writes. You read.")
                                .size(16.)
                                .color(palette().text),
                        );
                        ui.add_space(12.);
                        ui.colored_label(palette().muted, "Drop a folder or select a file to read");
                    });
                }
            });
        self.dialogs(ctx);
    }
}
fn pane_ui(ui: &mut Ui, id: &str, rect: Rect) -> Ui {
    let mut pane = ui.new_child(UiBuilder::new().id_salt(id).max_rect(rect));
    pane.set_clip_rect(ui.clip_rect().intersect(rect));
    pane
}
fn pane_header(ui: &mut Ui, title: &str, loading: bool, closable: bool) -> bool {
    let mut close = false;
    ui.add_space(5.);
    ui.horizontal(|ui| {
        ui.set_min_height(27.);
        ui.add_space(10.);
        let reserve = if closable { 44. } else { 10. } + if loading { 74. } else { 0. };
        let width = (ui.available_width() - reserve).max(10.);
        let label = Label::new(RichText::new(title).color(palette().accent).size(14.)).truncate();
        ui.add_sized(
            [
                width.min(ui.fonts(|f| {
                    f.layout_no_wrap(title.into(), FontId::proportional(14.), palette().accent)
                        .size()
                        .x
                        + 4.
                })),
                18.,
            ],
            label,
        )
        .on_hover_text(title);
        if loading {
            ui.label("Loading…");
        }
        if closable {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(6.);
                close = ui.small_button("×").on_hover_text("Close diff").clicked();
            });
        }
    });
    ui.add_space(4.);
    ui.separator();
    ui.add_space(6.);
    close
}
fn desktop_app(ctx: &Context, path: PathBuf, start: Instant) -> App {
    let mut app = initialize_with_folder(ctx, path, start, preferences::path("last-folder"));
    app.theme = theme::Theme::load(preferences::path("theme").as_deref());
    app.theme.apply(ctx);
    app
}

fn initialize(ctx: &Context, path: PathBuf, start: Instant) -> App {
    initialize_with_folder(ctx, path, start, None)
}

fn initialize_with_folder(
    ctx: &Context,
    path: PathBuf,
    start: Instant,
    last_folder: Option<PathBuf>,
) -> App {
    theme::Theme::default().apply(ctx);
    ctx.options_mut(|o| o.preload_font_glyphs = false);
    let mut fonts = ui_fonts();
    if cfg!(target_os = "macos") {
        add_japanese(&mut fonts);
    }
    ctx.set_fonts(fonts);
    let mut app = App {
        last_folder,
        font_loaded: cfg!(target_os = "macos"),
        start: Some(start),
        divider: split::View::editor_divider(),
        ..Default::default()
    };
    app.open(ctx, path);
    app
}
#[test]
fn project_starts_without_search_or_shell() {
    let ctx = Context::default();
    let mut app = initialize(&ctx, std::env::current_dir().unwrap(), Instant::now());
    let frame = ctx.run(RawInput::default(), |ctx| app.render(ctx));
    let labels = frame
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            Shape::Text(t) => Some(t.galley.text()),
            _ => None,
        })
        .collect::<Vec<_>>();
    for label in ["Files", "Diff", "Staged"] {
        assert!(labels.contains(&label));
    }
    assert!(!labels.iter().any(|s| s.starts_with("Find file")
        || *s == "Refresh"
        || *s == "Open…"
        || *s == "Terminal"));
    assert!(!app.chat.agents.scanned());
    assert!(
        app.sessions.iter().all(Option::is_none) && app.index.is_none() && app.pending.is_none()
    );
    assert!(app.tree.iter().all(|entry| entry.depth == 0));
}

#[test]
fn tree_shows_entries_without_root_name() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("private-home");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("example.rb"), "").unwrap();
    let ctx = Context::default();
    let mut app = initialize(&ctx, root, Instant::now());
    let frame = ctx.run(RawInput::default(), |ctx| app.render(ctx));
    let mut labels = frame.shapes.iter().filter_map(|s| match &s.shape {
        Shape::Text(t) => Some(t.galley.text()),
        _ => None,
    });
    assert!(!labels.clone().any(|label| label.contains("private-home")));
    assert!(labels.any(|label| label.contains("example.rb")));
}

#[test]
fn only_successful_project_changes_update_startup_folder() {
    let ctx = Context::default();
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let pref = base.join("last-folder");
    let mut app = initialize_with_folder(&ctx, base.clone(), Instant::now(), Some(pref.clone()));
    assert_eq!(preferences::restore(&pref), Some(base.clone()));
    let next = base.join("next-project");
    std::fs::create_dir(&next).unwrap();
    app.open(&ctx, next.clone());
    app.open(&ctx, base.join("missing"));
    assert_eq!(preferences::restore(&pref), Some(next));
}
