use super::Session;
use alacritty_terminal::{
    event::{Event as Signal, EventListener},
    grid::{Dimensions, Scroll},
    index::{Column, Line, Point},
    term::{
        cell::{Cell, Flags},
        TermMode,
    },
    vte::ansi::{Color, Processor},
    Term,
};
use egui::*;
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize};
use std::{
    io::{Read, Write},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    sync::{
        mpsc::{channel, Sender},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

struct Events(Sender<Vec<u8>>);
impl EventListener for Events {
    fn send_event(&self, e: Signal) {
        if let Signal::PtyWrite(s) = e {
            let _ = self.0.send(s.into_bytes());
        }
    }
}
#[derive(Clone, Copy, PartialEq)]
struct Size(usize, usize);
impl Dimensions for Size {
    fn columns(&self) -> usize {
        self.0
    }
    fn screen_lines(&self) -> usize {
        self.1
    }
    fn total_lines(&self) -> usize {
        self.1
    }
}
impl Size {
    fn pty(self) -> PtySize {
        PtySize {
            rows: self.1 as _,
            cols: self.0 as _,
            ..Default::default()
        }
    }
}
pub struct Shell {
    master: Box<dyn MasterPty + Send>,
    child: Box<dyn Child + Send + Sync>,
    screen: Arc<Mutex<Term<Events>>>,
    input: Sender<Vec<u8>>,
    size: Size,
    pub ended: bool,
    changed: Arc<AtomicBool>,
    last_read: Option<Instant>,
    wheel: f32,
    viewport: Option<(LayerId, Rect)>,
    wheel_pos: Option<Pos2>,
    preedit: String,
    session: Session,
}
impl Drop for Shell {
    fn drop(&mut self) {
        if !self.ended {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}
fn color(c: Color, default: Color32) -> Color32 {
    let i = match c {
        Color::Spec(rgb) => return Color32::from_rgb(rgb.r, rgb.g, rgb.b),
        Color::Named(n) => n as usize,
        Color::Indexed(i) => i as usize,
    };
    match i {
        0..=15 => {
            if super::theme::current() != super::theme::Theme::Terafox {
                return super::theme::ansi(i);
            }
            let n = [
                0x252933, 0xff8189, 0x86d9a3, 0xf4cb83, 0x86baff, 0xcd9df8, 0x6bddda, 0xced6df,
                0x788599, 0xff969d, 0xa7eab7, 0xffda99, 0x9bccff, 0xddb6ff, 0x93e4e3, 0xffffff,
            ][i] as u32;
            Color32::from_rgb((n >> 16) as _, (n >> 8) as _, n as _)
        }
        16..=231 => {
            let n = i - 16;
            let v = |k: usize| [0, 95, 135, 175, 215, 255][k % 6];
            Color32::from_rgb(v(n / 36), v(n / 6), v(n))
        }
        232..=255 => Color32::from_gray(8 + (i - 232) as u8 * 10),
        _ => default,
    }
}
fn key(k: Key, m: Modifiers, app: bool) -> Option<String> {
    if m.ctrl && k >= Key::A && k <= Key::Z {
        return Some(((k as u8 - Key::A as u8 + 1) as char).to_string());
    }
    match k {
        Key::ArrowLeft if m.mac_cmd => return Some("\x01".into()),
        Key::ArrowRight if m.mac_cmd => return Some("\x05".into()),
        Key::ArrowLeft if m.alt || m.ctrl => return Some("\x1bb".into()),
        Key::ArrowRight if m.alt || m.ctrl => return Some("\x1bf".into()),
        Key::Backspace if m.alt => return Some("\x17".into()),
        Key::Backspace if m.mac_cmd => return Some("\x15".into()),
        Key::Enter if m.shift => return Some("\x1b\r".into()),
        Key::Space if m.ctrl => return Some("\0".into()),
        Key::F1 | Key::F2 | Key::F3 | Key::F4 => {
            return Some(format!(
                "\x1bO{}",
                (b'P' + (k as u8 - Key::F1 as u8)) as char
            ))
        }
        Key::F5 | Key::F6 | Key::F7 | Key::F8 | Key::F9 | Key::F10 | Key::F11 | Key::F12 => {
            return Some(format!(
                "\x1b[{}~",
                [15, 17, 18, 19, 20, 21, 23, 24][k as usize - Key::F5 as usize]
            ))
        }
        _ => {}
    }
    let prefix = if app { "\x1bO" } else { "\x1b[" };
    Some(
        match k {
            Key::Enter => "\r",
            Key::Backspace => "\x7f",
            Key::Tab if m.shift => "\x1b[Z",
            Key::Tab => "\t",
            Key::Escape => "\x1b",
            Key::Delete => "\x1b[3~",
            Key::Home => "\x1b[H",
            Key::End => "\x1b[F",
            Key::PageUp => "\x1b[5~",
            Key::PageDown => "\x1b[6~",
            Key::ArrowUp | Key::ArrowDown | Key::ArrowRight | Key::ArrowLeft => {
                return Some(format!(
                    "{prefix}{}",
                    match k {
                        Key::ArrowUp => "A",
                        Key::ArrowDown => "B",
                        Key::ArrowRight => "C",
                        _ => "D",
                    }
                ))
            }
            _ => return None,
        }
        .into(),
    )
}
impl Shell {
    pub fn start(root: &Path, ctx: Context) -> Result<Self, Box<dyn std::error::Error>> {
        Self::spawn(
            root,
            ctx,
            std::env::var_os("SHELL").unwrap_or_else(|| "/bin/sh".into()),
            &["-l"],
        )
    }
    pub fn agent(
        root: &Path,
        ctx: Context,
        session: Session,
        path: &Path,
        prompt: Option<&str>,
    ) -> Result<Self, String> {
        let args = session.arguments(prompt);
        let mut shell = Self::spawn(root, ctx, path.into(), &args)
            .map_err(|e| format!("{}: {e}", session.label()))?;
        shell.session = session;
        Ok(shell)
    }
    pub fn instruct(&mut self, prompt: &str) -> Result<(), String> {
        if self.session == Session::Shell || self.exited() {
            return Err("No active agent".into());
        }
        if !self
            .screen
            .lock()
            .unwrap()
            .mode()
            .contains(TermMode::BRACKETED_PASTE)
        {
            return Err(format!(
                "{} is not ready. Check the terminal and retry.",
                self.session.label()
            ));
        }
        self.input
            .send(format!("\x1b[200~{prompt}\x1b[201~\r").into_bytes())
            .map_err(|_| "Terminal closed".to_owned())
    }
    pub fn exited(&mut self) -> bool {
        self.child.try_wait().ok().flatten().is_some()
    }
    fn spawn(
        root: &Path,
        ctx: Context,
        program: std::ffi::OsString,
        args: &[&str],
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let size = Size(90, 15);
        let pair = portable_pty::native_pty_system().openpty(size.pty())?;
        let mut command = CommandBuilder::new(program);
        command.cwd(root);
        command.env("TERM", "xterm-256color");
        command.args(args);
        let mut reader = pair.master.try_clone_reader()?;
        let mut writer = pair.master.take_writer()?;
        let child = pair.slave.spawn_command(command)?;
        let (input, rx) = channel::<Vec<u8>>();
        thread::spawn(move || {
            for bytes in rx {
                if writer.write_all(&bytes).is_err() {
                    break;
                }
            }
        });
        let screen = Arc::new(Mutex::new(Term::new(
            Default::default(),
            &size,
            Events(input.clone()),
        )));
        let changed = Arc::new(AtomicBool::new(true));
        let updated = changed.clone();
        let target = screen.clone();
        thread::spawn(move || {
            let mut parser = Processor::<alacritty_terminal::vte::ansi::StdSyncHandler>::new();
            let mut buf = [0; 16384];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                parser.advance(&mut *target.lock().unwrap(), &buf[..n]);
                updated.store(true, Ordering::Release);
                ctx.request_repaint();
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        });
        Ok(Self {
            master: pair.master,
            child,
            screen,
            input,
            size,
            ended: false,
            changed,
            last_read: None,
            wheel: 0.,
            viewport: None,
            wheel_pos: None,
            preedit: String::new(),
            session: Session::Shell,
        })
    }
    pub fn transcript(&mut self, ctx: &Context) -> Option<String> {
        if !self.changed.load(Ordering::Acquire) {
            return None;
        }
        if let Some(wait) = self
            .last_read
            .and_then(|t| Duration::from_millis(120).checked_sub(t.elapsed()))
        {
            ctx.request_repaint_after(wait);
            return None;
        }
        self.changed.store(false, Ordering::Release);
        self.last_read = Some(Instant::now());
        let term = self.screen.lock().ok()?;
        Some(term.bounds_to_string(
            Point::new(Line(-(term.history_size().min(600) as i32)), Column(0)),
            Point::new(term.bottommost_line(), term.last_column()),
        ))
    }
    pub fn route_scroll(&mut self, ctx: &Context, input: &mut RawInput) {
        let Some((layer, rect)) = self.viewport else {
            return;
        };
        if !input
            .events
            .iter()
            .any(|e| matches!(e, Event::MouseWheel { .. }))
        {
            return;
        }
        let mut pointer = ctx.pointer_hover_pos();
        input.events.retain(|event| {
            match event {
                Event::PointerMoved(pos) | Event::PointerButton { pos, .. } => pointer = Some(*pos),
                Event::PointerGone => pointer = None,
                Event::MouseWheel {
                    unit,
                    delta,
                    modifiers,
                } if !modifiers.ctrl && !modifiers.command && !modifiers.mac_cmd => {
                    let Some(pos) =
                        pointer.filter(|p| rect.contains(*p) && ctx.layer_id_at(*p) == Some(layer))
                    else {
                        return true;
                    };
                    let points = match unit {
                        MouseWheelUnit::Point => 1.,
                        MouseWheelUnit::Line => ctx.options(|o| o.line_scroll_speed),
                        MouseWheelUnit::Page => self.size.1 as f32 * 12.,
                    };
                    self.wheel += delta.y * points;
                    self.wheel_pos = Some(pos);
                    return false;
                }
                _ => {}
            }
            true
        });
    }
    pub fn draw(&mut self, ui: &mut Ui, active: &mut bool) {
        self.ended = self.exited();
        let layout = TerminalLayout::new(ui.painter());
        let cell = layout.cell;
        let (outer, response) = ui.allocate_exact_size(ui.available_size(), Sense::click());
        self.viewport = Some((ui.layer_id(), ui.clip_rect().intersect(outer)));
        let rect = Rect::from_min_max(outer.min, outer.max - vec2(10., 0.));
        if ui.input(|i| i.pointer.any_pressed()) {
            *active = !self.ended && ui.rect_contains_pointer(outer);
            if !*active {
                self.preedit.clear();
                response.surrender_focus()
            }
        }
        if *active && !self.ended {
            response.request_focus();
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    response.id,
                    EventFilter {
                        tab: true,
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        escape: true,
                    },
                )
            });
        }
        let size = Size(
            ((rect.width() / cell.x) as usize).max(4),
            ((rect.height() / cell.y) as usize).max(2),
        );
        let mut term = self.screen.lock().unwrap();
        if size != self.size {
            let _ = self.master.resize(size.pty());
            term.resize(size);
            self.size = size
        }
        if let Some(pos) = self.wheel_pos.take() {
            let lines = (self.wheel / 12.).trunc() as i32;
            if lines != 0 {
                self.wheel -= lines as f32 * 12.;
                if term.mode().contains(TermMode::ALT_SCREEN) {
                    let point = pos - rect.min;
                    let seq = if term.mode().contains(TermMode::SGR_MOUSE)
                        && term.mode().intersects(TermMode::MOUSE_MODE)
                    {
                        format!(
                            "\x1b[<{};{};{}M",
                            if lines > 0 { 64 } else { 65 },
                            1 + (point.x / cell.x) as usize,
                            1 + (point.y / cell.y) as usize
                        )
                    } else if lines > 0 {
                        "\x1b[5~".into()
                    } else {
                        "\x1b[6~".into()
                    };
                    let _ = self.input.send(
                        seq.repeat(if seq.starts_with("\x1b[<") {
                            lines.unsigned_abs().min(12) as usize
                        } else {
                            1
                        })
                        .into_bytes(),
                    );
                } else {
                    term.scroll_display(Scroll::Delta(lines))
                }
            }
        }
        let history = term.history_size();
        if history > 0 {
            let rail = Rect::from_min_max(pos2(rect.right() + 1., rect.top()), outer.max);
            let handle = (rail.height() * size.1 as f32 / (history + size.1) as f32)
                .max(22.)
                .min(rail.height());
            let travel = rail.height() - handle;
            let drag = ui.interact(rail, response.id.with("history"), Sense::click_and_drag());
            if travel > 0. && (drag.dragged() || drag.clicked()) {
                if let Some(pt) = drag.interact_pointer_pos() {
                    let offset = ((rail.bottom() - pt.y - handle / 2.) / travel).clamp(0., 1.)
                        * history as f32;
                    let delta = offset.round() as i32 - term.grid().display_offset() as i32;
                    term.scroll_display(Scroll::Delta(delta));
                }
            }
            let y =
                rail.top() + travel * (1. - term.grid().display_offset() as f32 / history as f32);
            ui.painter().rect_filled(
                Rect::from_min_size(pos2(rail.left() + 2., y), vec2(5., handle)),
                3.,
                if drag.hovered() || drag.dragged() {
                    super::palette().accent
                } else {
                    Color32::from_gray(82)
                },
            );
        }
        if *active && !self.ended {
            let events = ui.input_mut(|i| {
                let mut keys = Vec::new();
                i.events.retain(|e| {
                    if matches!(
                        e,
                        Event::Key { .. }
                            | Event::Text(_)
                            | Event::Ime(_)
                            | Event::Paste(_)
                            | Event::Copy
                            | Event::Cut
                    ) {
                        keys.push(e.clone());
                        false
                    } else {
                        true
                    }
                });
                keys
            });
            let composing = !self.preedit.is_empty()
                || events
                    .iter()
                    .any(|e| matches!(e, Event::Ime(ImeEvent::Preedit(_) | ImeEvent::Commit(_))));
            for event in events {
                let s = match event {
                    Event::Ime(ImeEvent::Preedit(s)) => {
                        self.preedit = s;
                        continue;
                    }
                    Event::Ime(ImeEvent::Disabled) => {
                        self.preedit.clear();
                        continue;
                    }
                    Event::Ime(ImeEvent::Commit(s)) => {
                        self.preedit.clear();
                        s
                    }
                    Event::Text(s) => s,
                    Event::Key { .. } if composing => continue,
                    Event::Key {
                        key: k,
                        pressed: true,
                        modifiers: m,
                        ..
                    } if !term.mode().contains(TermMode::ALT_SCREEN)
                        && (m.shift || m.mac_cmd)
                        && matches!(
                            k,
                            Key::PageUp
                                | Key::PageDown
                                | Key::Home
                                | Key::End
                                | Key::ArrowUp
                                | Key::ArrowDown
                        ) =>
                    {
                        term.scroll_display(match k {
                            Key::PageUp => Scroll::PageUp,
                            Key::PageDown => Scroll::PageDown,
                            Key::Home | Key::ArrowUp => Scroll::Top,
                            _ => Scroll::Bottom,
                        });
                        continue;
                    }
                    Event::Paste(s) if term.mode().contains(TermMode::BRACKETED_PASTE) => {
                        format!("\x1b[200~{}\x1b[201~", s.replace('\x1b', ""))
                    }
                    Event::Paste(s) => s,
                    Event::Copy if cfg!(target_os = "linux") => "\x03".into(),
                    Event::Cut if cfg!(target_os = "linux") => "\x18".into(),
                    Event::Key {
                        key: k,
                        pressed: true,
                        modifiers: m,
                        ..
                    } => match key(k, m, term.mode().contains(TermMode::APP_CURSOR)) {
                        Some(s) => s,
                        None => continue,
                    },
                    _ => continue,
                };
                term.scroll_display(Scroll::Bottom);
                let _ = self.input.send(s.into_bytes());
            }
        }
        let p = ui.painter_at(rect);
        layout.paint(&p, rect.min, &term, *active && !self.ended);
        if *active && !self.ended {
            let grid = term.grid();
            let cursor = grid.cursor.point;
            let pos = rect.min
                + vec2(
                    cursor.column.0 as f32 * cell.x,
                    (cursor.line.0 + grid.display_offset() as i32) as f32 * cell.y,
                );
            ui.ctx().output_mut(|o| {
                o.ime = Some(output::IMEOutput {
                    rect,
                    cursor_rect: Rect::from_min_size(pos, cell),
                })
            });
            if !self.preedit.is_empty() {
                let font = if ui.fonts(|f| f.families().contains(&crate::chat::inline_family())) {
                    FontId::new(crate::CODE_SIZE, crate::chat::inline_family())
                } else {
                    layout.font.clone()
                };
                let text = p.layout_no_wrap(self.preedit.clone(), font, super::palette().text);
                let pt = pos2(
                    pos.x.min(rect.right() - text.size().x).max(rect.left()),
                    pos.y,
                );
                p.rect_filled(
                    Rect::from_min_size(pt, vec2(text.size().x, cell.y)),
                    2.,
                    crate::palette().selection,
                );
                let offset = layout.baseline
                    - text.rows[0]
                        .glyphs
                        .first()
                        .map_or(layout.baseline, |g| g.pos.y);
                p.galley(pt + vec2(0., offset), text, super::palette().text);
            }
        }
    }
}

struct TerminalLayout {
    font: FontId,
    cell: Vec2,
    baseline: f32,
}
impl TerminalLayout {
    fn new(p: &Painter) -> Self {
        let font = crate::code_font();
        let reference = p.layout_no_wrap("H".into(), font.clone(), super::palette().text);
        let cell = vec2(reference.rows[0].glyphs[0].advance_width, 21.);
        let baseline =
            reference.rows[0].glyphs[0].pos.y + cell.y * 0.5 - reference.mesh_bounds.center().y;
        Self {
            font,
            cell,
            baseline,
        }
    }
    fn colors(c: &Cell) -> (Color32, Color32) {
        let fg = color(c.fg, super::palette().text);
        let bg = color(c.bg, super::palette().bg);
        if c.flags.contains(Flags::INVERSE) {
            (bg, fg)
        } else {
            (fg, bg)
        }
    }
    fn paint(&self, p: &Painter, origin: Pos2, term: &Term<Events>, active: bool) {
        let grid = term.grid();
        let columns = grid.columns();
        let offset = grid.display_offset() as i32;
        for y in 0..grid.screen_lines() {
            let row = &grid[Line(y as i32 - offset)];
            let top = origin.y + y as f32 * self.cell.y;
            let mut start = 0;
            let mut background = super::palette().bg;
            for x in 0..=columns {
                let next = if x == columns {
                    super::palette().bg
                } else {
                    Self::colors(&row[Column(x)]).1
                };
                if next != background {
                    if background != super::palette().bg {
                        let pos = pos2(origin.x + start as f32 * self.cell.x, top);
                        p.rect_filled(
                            Rect::from_min_size(
                                pos,
                                vec2((x - start) as f32 * self.cell.x, self.cell.y),
                            ),
                            0.,
                            background,
                        );
                    }
                    start = x;
                    background = next;
                }
            }
        }
        for y in 0..grid.screen_lines() {
            let row = &grid[Line(y as i32 - offset)];
            let top = origin.y + y as f32 * self.cell.y;
            for x in 0..columns {
                let c = &row[Column(x)];
                if c.c == ' '
                    || c.flags.intersects(
                        Flags::HIDDEN | Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER,
                    )
                {
                    continue;
                }
                let fg = Self::colors(c).0;
                let galley = p.layout_no_wrap(c.c.to_string(), self.font.clone(), fg);
                let Some(glyph) = galley.rows.first().and_then(|r| r.glyphs.first()) else {
                    continue;
                };
                let width = if c.flags.contains(Flags::WIDE_CHAR) {
                    self.cell.x * 2.
                } else {
                    self.cell.x
                };
                let pos = pos2(
                    origin.x + x as f32 * self.cell.x + (width - glyph.advance_width) * 0.5,
                    top + self.baseline - glyph.pos.y,
                );
                p.galley(pos, galley, fg);
            }
        }
        if active && term.mode().contains(TermMode::SHOW_CURSOR) {
            let point = grid.cursor.point;
            let pos = origin
                + vec2(
                    point.column.0 as f32 * self.cell.x,
                    (point.line.0 + offset) as f32 * self.cell.y,
                );
            p.rect_filled(
                Rect::from_min_size(pos, vec2(2., self.cell.y)),
                0.,
                super::palette().accent,
            );
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "macos")]
    #[test]
    fn highlighted_japanese_and_latin_share_the_grid() {
        for scale in [1., 2.] {
            let ctx = Context::default();
            ctx.set_pixels_per_point(scale);
            let mut app = crate::initialize(
                &ctx,
                std::env::current_dir().unwrap(),
                std::time::Instant::now(),
            );
            app.needs_font = true;
            let _ = ctx.run(RawInput::default(), |ctx| app.render(ctx));
            let (tx, _) = channel();
            let mut term = Term::new(Default::default(), &Size(76, 4), Events(tx));
            let mut parser = Processor::<alacritty_terminal::vte::ansi::StdSyncHandler>::new();
            let input="\x1b[48;2;77;77;77m> URL string これ html_url って何を保持しているの？\x1b[K\x1b[0m\r\n\r\n  これは JSON の html_url を Go の URL フィールドに格納する指定です。";
            parser.advance(&mut term, input.as_bytes());
            let mut cell = Vec2::ZERO;
            let frame = ctx.run(RawInput::default(), |ctx| {
                let p = ctx.layer_painter(LayerId::background());
                let layout = TerminalLayout::new(&p);
                cell = layout.cell;
                layout.paint(&p, Pos2::ZERO, &term, false);
            });
            let mut baseline = None;
            let mut count = 0;
            let mut highlight = false;
            for shape in &frame.shapes {
                match &shape.shape {
                    Shape::Rect(r) => {
                        assert_eq!(count, 0);
                        highlight |= r.fill == Color32::from_gray(77);
                    }
                    Shape::Text(t) => {
                        let glyph = &t.galley.rows[0].glyphs[0];
                        let y = t.pos.y + glyph.pos.y;
                        let row = (y / cell.y).floor();
                        let relative = y - row * cell.y;
                        assert!((relative - *baseline.get_or_insert(relative)).abs() < 0.01);
                        let bounds = t.galley.mesh_bounds.translate(t.pos.to_vec2());
                        assert!(
                            bounds.top() >= row * cell.y && bounds.bottom() <= (row + 1.) * cell.y,
                            "{} {:?}",
                            glyph.chr,
                            bounds
                        );
                        if glyph.chr == 'こ' && row == 0. {
                            let center = t.pos.x + glyph.advance_width * 0.5;
                            assert!((center - cell.x * 14.).abs() < 0.01);
                            assert!(bounds.width() > cell.x);
                        }
                        count += 1;
                    }
                    _ => {}
                }
            }
            assert!(highlight && count > 40);
        }
    }
    #[test]
    fn ctrl_c() {
        assert_eq!(key(Key::C, Modifiers::CTRL, false).as_deref(), Some("\x03"))
    }
    #[test]
    fn shell_output_reaches_screen() {
        let shell = Shell::spawn(
            Path::new("."),
            Context::default(),
            "/bin/sh".into(),
            &["-c", "printf 'yomu'"],
        )
        .unwrap();
        for _ in 0..100 {
            let s: String = (0..4)
                .map(|i| shell.screen.lock().unwrap().grid()[Line(0)][Column(i)].c)
                .collect();
            if s == "yomu" {
                return;
            }
            thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("No terminal output")
    }
}

#[cfg(test)]
impl Shell {
    pub fn fixture(ctx: Context, path: &Path) -> Self {
        let mut s = Self::spawn(
            Path::new("."),
            ctx,
            "/bin/sh".into(),
            &[
                "-c",
                r#"stty raw -echo && printf '\033[?2004h' && cat > "$1""#,
                "fixture",
                path.to_str().unwrap(),
            ],
        )
        .unwrap();
        for _ in 0..200 {
            if s.screen
                .lock()
                .unwrap()
                .mode()
                .contains(TermMode::BRACKETED_PASTE)
            {
                assert!(s.instruct("hello").is_err());
                s.session = Session::Codex;
                return s;
            }
            thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("PTY not ready")
    }
}
#[cfg(test)]
impl Shell {
    pub fn simulated(ctx: Context, script: &str) -> Self {
        Self::spawn(Path::new("."), ctx, "/bin/sh".into(), &["-c", script]).unwrap()
    }
}
#[cfg(test)]
mod interaction_tests {
    use super::*;
    fn render(ctx: &Context, shell: &mut Shell, focus: &mut bool, events: Vec<Event>) {
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(650., 225.))),
            events,
            ..Default::default()
        };
        shell.route_scroll(ctx, &mut input);
        let _ = ctx.run(input, |ctx| {
            CentralPanel::default().show(ctx, |ui| shell.draw(ui, focus));
        });
    }
    fn press(key: Key, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }
    #[test]
    fn terminal_wheel_does_not_move_thread_or_code() {
        let ctx = Context::default();
        let mut app = crate::initialize(&ctx, std::env::current_dir().unwrap(), Instant::now());
        app.show_tree = false;
        app.source = Some(crate::Source::File(app.root.join("main.rs")));
        app.doc = Some(crate::Doc::new("line\n".repeat(100)));
        app.handle_chat(&ctx, crate::Action::Open(15));
        for i in 0..12 {
            app.chat.draft.as_mut().unwrap().text = format!("question-{i}");
            app.chat.sent(Session::Codex);
        }
        app.term = true;
        let shell = Shell::fixture(ctx.clone(), Path::new("/dev/null"));
        let mut parser = Processor::<alacritty_terminal::vte::ansi::StdSyncHandler>::new();
        parser.advance(
            &mut *shell.screen.lock().unwrap(),
            "sample\r\n".repeat(100).as_bytes(),
        );
        app.sessions[0] = Some(shell);
        let frame = |app: &mut crate::App, events| {
            let mut input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(960., 700.))),
                events,
                ..Default::default()
            };
            app.raw_input_hook(&ctx, &mut input);
            let out = ctx.run(input, |ctx| app.render(ctx));
            let input = ctx
                .read_response(Id::new(("instruction", 15usize)))
                .unwrap()
                .rect;
            let message = out.shapes.iter().find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == "question-11" => Some(t.pos.y),
                _ => None,
            });
            (input, message)
        };
        for _ in 0..5 {
            frame(&mut app, vec![]);
        }
        let before = frame(&mut app, vec![]);
        assert!(before.1.is_some());
        let wheel = |y| Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(0., y),
            modifiers: Modifiers::NONE,
        };
        let terminal = Event::PointerMoved(pos2(225., 550.));
        let thread = Event::PointerMoved(pos2(225., before.0.top() - 48.));
        let offset = |app: &crate::App| {
            app.sessions[0]
                .as_ref()
                .unwrap()
                .screen
                .lock()
                .unwrap()
                .grid()
                .display_offset()
        };
        assert_eq!(frame(&mut app, vec![terminal.clone(), wheel(120.)]), before);
        assert_eq!(offset(&app), 10);
        frame(&mut app, vec![thread.clone()]);
        assert_eq!(frame(&mut app, vec![]), before);
        frame(&mut app, vec![terminal.clone(), wheel(-120.)]);
        assert_eq!(offset(&app), 0);
        frame(&mut app, vec![thread.clone()]);
        assert_eq!(frame(&mut app, vec![]), before);
        frame(
            &mut app,
            vec![terminal.clone(), wheel(6.), wheel(6.), thread.clone()],
        );
        assert_eq!(offset(&app), 1);
        assert_eq!(frame(&mut app, vec![]), before);
        frame(
            &mut app,
            vec![terminal, wheel(-240.), Event::PointerMoved(pos2(20., 140.))],
        );
        assert_eq!(frame(&mut app, vec![]), before);
        frame(&mut app, vec![thread, wheel(120.)]);
        assert_ne!(frame(&mut app, vec![]).1, before.1);
        assert_eq!(offset(&app), 0);
    }
    #[test]
    fn wheel_and_keyboard_scroll_both_ways() {
        let ctx = Context::default();
        let mut shell = Shell::fixture(ctx.clone(), Path::new("/dev/null"));
        let mut active = true;
        render(&ctx, &mut shell, &mut active, vec![]);
        let mut parser = Processor::<alacritty_terminal::vte::ansi::StdSyncHandler>::new();
        parser.advance(
            &mut *shell.screen.lock().unwrap(),
            "sample\r\n".repeat(75).as_bytes(),
        );
        let wheel = |y| Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(0., y),
            modifiers: Modifiers::default(),
        };
        let offset = |s: &Shell| s.screen.lock().unwrap().grid().display_offset();
        render(
            &ctx,
            &mut shell,
            &mut active,
            vec![Event::PointerMoved(pos2(90., 90.)), wheel(60.)],
        );
        assert_eq!(offset(&shell), 5);
        render(&ctx, &mut shell, &mut active, vec![wheel(-36.)]);
        assert_eq!(offset(&shell), 2);
        render(
            &ctx,
            &mut shell,
            &mut active,
            vec![press(Key::PageUp, Modifiers::SHIFT)],
        );
        assert!(offset(&shell) > 2);
        render(
            &ctx,
            &mut shell,
            &mut active,
            vec![press(Key::End, Modifiers::SHIFT)],
        );
        assert_eq!(offset(&shell), 0);
    }
    #[test]
    fn click_then_type_and_commit_ime() {
        let ctx = Context::default();
        let path = std::env::temp_dir().join(format!("yomu-keys-{}", std::process::id()));
        let mut shell = Shell::fixture(ctx.clone(), &path);
        let mut active = false;
        render(&ctx, &mut shell, &mut active, vec![]);
        let pos = pos2(35., 50.);
        for pressed in [true, false] {
            render(
                &ctx,
                &mut shell,
                &mut active,
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
        }
        assert!(active);
        render(
            &ctx,
            &mut shell,
            &mut active,
            vec![
                Event::Text("abc".into()),
                press(Key::Tab, Modifiers::NONE),
                press(Key::ArrowUp, Modifiers::NONE),
            ],
        );
        render(
            &ctx,
            &mut shell,
            &mut active,
            vec![Event::Ime(ImeEvent::Preedit("に".into()))],
        );
        render(
            &ctx,
            &mut shell,
            &mut active,
            vec![
                Event::Ime(ImeEvent::Commit("日".into())),
                press(Key::Enter, Modifiers::NONE),
            ],
        );
        render(
            &ctx,
            &mut shell,
            &mut active,
            vec![
                press(Key::Enter, Modifiers::NONE),
                press(Key::C, Modifiers::CTRL),
            ],
        );
        let expected = "abc\t\x1b[A日\r\x03";
        for _ in 0..100 {
            if std::fs::read_to_string(&path).unwrap_or_default() == expected {
                break;
            }
            thread::sleep(Duration::from_millis(5))
        }
        let bytes = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(bytes, expected);
    }
}
