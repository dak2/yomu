use super::*;
use rustix::fs::{access, Access};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Session {
    #[default]
    Shell,
    Codex,
    Claude,
    Gemini,
    OpenCode,
    Cursor,
}

impl Session {
    pub const AGENTS: [Self; 5] = [
        Self::Codex,
        Self::Claude,
        Self::Gemini,
        Self::OpenCode,
        Self::Cursor,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Shell => "Shell",
            Self::Codex => "Codex",
            Self::Claude => "Claude Code",
            Self::Gemini => "Gemini CLI",
            Self::OpenCode => "OpenCode",
            Self::Cursor => "Cursor Agent",
        }
    }
    fn command(self) -> &'static str {
        match self {
            Self::Shell => unreachable!(),
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::Gemini => "gemini",
            Self::OpenCode => "opencode",
            Self::Cursor => "cursor-agent",
        }
    }
    pub fn arguments(self, prompt: Option<&str>) -> Vec<&str> {
        match (self, prompt) {
            (Self::Codex, _) => std::iter::once("--no-alt-screen").chain(prompt).collect(),
            (_, None) => vec![],
            (Self::Gemini, Some(text)) => vec!["-i", text],
            (Self::OpenCode, Some(text)) => vec!["--prompt", text],
            (_, Some(text)) => vec![text],
        }
    }
}
#[derive(Default)]
pub struct Agents {
    found: Option<Vec<(Session, PathBuf)>>,
}
impl Agents {
    fn executable(path: &Path) -> bool {
        path.is_file() && access(path, Access::EXEC_OK).is_ok()
    }
    fn scan(dirs: &[PathBuf]) -> Vec<(Session, PathBuf)> {
        Session::AGENTS
            .into_iter()
            .filter_map(|session| {
                let path = dirs
                    .iter()
                    .filter(|d| d.is_absolute())
                    .map(|dir| dir.join(session.command()))
                    .find(|p| Self::executable(p))?;
                Some((session, path))
            })
            .collect()
    }
    fn directories() -> Vec<PathBuf> {
        let mut dirs: Vec<_> = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .filter(|p| p.is_absolute())
            .collect();
        if let Some(home) = std::env::var_os("HOME") {
            let home = PathBuf::from(home);
            dirs.extend(
                [
                    ".local/bin",
                    ".opencode/bin",
                    ".bun/bin",
                    ".npm-global/bin",
                    ".volta/bin",
                ]
                .map(|p| home.join(p)),
            );
        }
        dirs.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
        #[cfg(target_os = "macos")]
        dirs.push(
            "/Applications/ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS"
                .into(),
        );
        dirs
    }
    pub fn detect(&mut self) {
        self.found
            .get_or_insert_with(|| Self::scan(&Self::directories()));
    }
    pub fn path(&self, session: Session) -> Option<&Path> {
        self.list()
            .iter()
            .find(|(id, _)| *id == session)
            .map(|(_, path)| path.as_path())
    }
    pub fn list(&self) -> &[(Session, PathBuf)] {
        self.found.as_deref().unwrap_or_default()
    }
    pub fn scanned(&self) -> bool {
        self.found.is_some()
    }
}

pub fn inline_family() -> FontFamily {
    FontFamily::Name("inline".into())
}
fn input_style(ctx: &Context) -> (FontId, Margin) {
    ctx.fonts(|fonts| {
        let family = inline_family();
        let mut margin = Margin::symmetric(7, 5);
        if !fonts.families().contains(&family) {
            return (FontId::proportional(15.), margin);
        }
        let font = FontId::new(15., family);
        let sample = fonts.layout_no_wrap("H".into(), font.clone(), palette().text);
        let glyph = &sample.rows[0].glyphs[0];
        let center = glyph.pos.y + glyph.uv_rect.offset.y + glyph.uv_rect.size.y / 2.;
        margin.top = (15. - center).round().max(0.) as i8;
        margin.bottom = (30. - sample.size().y - margin.top as f32).round().max(0.) as i8;
        (font, margin)
    })
}

fn instruction_field(ui: &mut Ui, edit: TextEdit<'_>, margin: Margin) -> Response {
    let layer = ui.layer_id();
    let selection = ui.visuals().selection.bg_fill;
    let start = ui.ctx().graphics_mut(|g| g.entry(layer).next_idx());
    let field = ui.add_sized([ui.available_width() - 66., 30.], edit.margin(margin));
    if !field.has_focus() {
        return field;
    }
    let frame = field.rect + margin;
    let center = frame.center().y;
    let half_height = 8.;
    let top = center - half_height;
    let bottom = center + half_height;
    let clip = ui.clip_rect().intersect(frame);
    ui.ctx().graphics_mut(|g| {
        let list = g.entry(layer);
        for i in start.0..list.next_idx().0 {
            list.mutate_shape(layers::ShapeIdx(i), |item| {
                if let Shape::Text(text) = &mut item.shape {
                    if text
                        .galley
                        .rows
                        .iter()
                        .any(|r| r.visuals.mesh.vertices.iter().any(|v| v.color == selection))
                    {
                        for row in &mut std::sync::Arc::make_mut(&mut text.galley).rows {
                            for v in &mut row.visuals.mesh.vertices {
                                if v.color == selection {
                                    v.pos.y = if v.pos.y <= row.rect.center().y {
                                        top - 1.0 - text.pos.y
                                    } else {
                                        bottom + 1.0 - text.pos.y
                                    };
                                }
                            }
                            row.visuals.mesh_bounds = row.visuals.mesh.calc_bounds();
                        }
                        item.clip_rect = clip;
                    }
                }
                if let Shape::LineSegment { points, .. } = &mut item.shape {
                    if points[0].x != points[1].x {
                        return;
                    }
                    points[0].y = top;
                    points[1].y = bottom;
                    item.clip_rect = clip;
                }
            });
        }
    });
    ui.ctx().output_mut(|out| {
        if let Some(ime) = out.ime.as_mut() {
            ime.cursor_rect.min.y = top;
            ime.cursor_rect.max.y = bottom;
        }
    });
    field
}

pub struct Draft {
    pub is_diff: bool,
    pub row: usize,
    pub text: String,
    pub focus: bool,
    pub location: String,
    pub has_thread: bool,
}
impl Draft {
    pub fn new(root: &Path, source: &Source, doc: &Doc, row: usize) -> Self {
        let location = match source {
            Source::File(p) => format!(
                "{}:{}",
                p.strip_prefix(root).unwrap_or(p).display(),
                row + 1
            ),
            Source::Diff(staged) => {
                let kind = if *staged {
                    "git diff --cached"
                } else {
                    "git diff"
                };
                let header = (0..=row)
                    .rev()
                    .map(|i| doc.line(i))
                    .find(|s| s.starts_with("diff --git "))
                    .unwrap_or_default();
                format!("{kind}, line {} · {header}", row + 1)
            }
        };
        Self {
            is_diff: matches!(source, Source::Diff(_)),
            row,
            text: String::new(),
            focus: true,
            location,
            has_thread: false,
        }
    }
    pub fn rows(&self, available: f32) -> usize {
        if self.has_thread {
            ((available - 32.) / 21.).floor().clamp(7., 15.) as usize
        } else {
            4
        }
    }
    pub fn prompt(&self, doc: &Doc) -> String {
        let line = doc.line(self.row);
        let end = line.char_indices().nth(512).map_or(line.len(), |(i, _)| i);
        format!(
            "[{}] {}{}\n{}",
            self.location,
            &line[..end],
            if end < line.len() { "…" } else { "" },
            self.text.trim()
        )
        .chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .collect()
    }
    fn draw(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        target: &mut Option<Session>,
        agents: &Agents,
        threads: &conversation::Threads,
    ) -> Action {
        let mut action = Action::None;
        let p = ui.painter();
        p.rect_filled(rect, 6., palette().surface);
        p.rect_filled(
            Rect::from_min_size(rect.min, vec2(3., rect.height())),
            2.,
            palette().accent,
        );
        let mut inner = ui.new_child(
            UiBuilder::new()
                .max_rect(rect.shrink2(vec2(10., 6.)))
                .layout(Layout::top_down(Align::Min)),
        );
        inner.horizontal(|ui| {
            if let Some(current) = *target {
                ComboBox::from_id_salt("agent")
                    .width(124.)
                    .selected_text(RichText::new(current.label()).color(palette().accent))
                    .show_ui(ui, |ui| {
                        for (agent, path) in agents.list() {
                            if ui
                                .selectable_value(target, Some(*agent), agent.label())
                                .on_hover_text({
                                    std::env::var_os("HOME")
                                        .and_then(|home| path.strip_prefix(home).ok())
                                        .map(|relative| Path::new("~").join(relative))
                                        .unwrap_or_else(|| path.to_path_buf())
                                        .display()
                                        .to_string()
                                })
                                .clicked()
                            {
                                self.focus = true
                            }
                        }
                    });
            } else {
                ui.colored_label(palette().muted, "No agents found");
            }
            if self.has_thread {
                ui.label(
                    RichText::new(format!("Thread · {}", threads.count(&self.location)))
                        .color(palette().muted)
                        .size(12.),
                );
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.small_button("×").on_hover_text("Cancel (Esc)").clicked() {
                    action = Action::Cancel
                }
                ui.add(
                    Label::new(
                        RichText::new(&self.location)
                            .color(palette().muted)
                            .size(12.),
                    )
                    .truncate(),
                )
                .on_hover_text(&self.location);
            });
        });
        let (font, margin) = input_style(ui.ctx());
        if self.has_thread {
            inner.add_space(3.);
            threads.show(&mut inner, &self.location, rect.height() - 78., &font);
        }
        inner.add_space(5.);
        inner.horizontal(|ui| {
            let id = Id::new(("instruction", self.row));
            if self.focus {
                ui.memory_mut(|memory| memory.request_focus(id));
            }
            let field = instruction_field(
                ui,
                TextEdit::singleline(&mut self.text)
                    .id(id)
                    .font(font)
                    .hint_text(
                        RichText::new(if self.has_thread {
                            "Follow up…"
                        } else {
                            "Ask about this line…"
                        })
                        .color(palette().hint),
                    ),
                margin,
            );
            if self.focus {
                self.focus = false;
            }
            let enter = field.lost_focus()
                && ui.input(|i| {
                    i.key_pressed(Key::Enter)
                        && !i.events.iter().any(|e| {
                            matches!(e, Event::Ime(ImeEvent::Commit(_) | ImeEvent::Preedit(_)))
                        })
                });
            let ok = target.is_some() && !self.text.trim().is_empty();
            let send = ui
                .add_enabled(
                    ok,
                    Button::new(RichText::new("Send").color(palette().bg).strong())
                        .fill(if ok {
                            palette().accent
                        } else {
                            palette().muted
                        })
                        .min_size(vec2(58., 29.)),
                )
                .clicked();
            if ok && (send || enter) {
                field.request_focus();
                action = Action::Send
            } else if enter {
                field.request_focus()
            }
        });
        action
    }
}
#[derive(PartialEq, Debug)]
pub enum Action {
    None,
    Open(usize),
    Cancel,

    Send,
}
#[derive(Default)]
pub struct Chat {
    pub draft: Option<Draft>,
    pub target: Option<Session>,
    pub agents: Agents,
    pub threads: conversation::Threads,
}
impl Chat {
    pub fn sent(&mut self, target: Session) {
        if let Some(draft) = self.draft.as_mut() {
            self.threads
                .record(&draft.location, target, std::mem::take(&mut draft.text));
            draft.has_thread = true;
            draft.focus = true;
        }
    }

    pub fn detect(&mut self) {
        self.agents.detect();
        if self.target.is_none_or(|s| self.agents.path(s).is_none()) {
            self.target = self.agents.list().first().map(|(s, _)| *s);
        }
    }
    pub fn rescan(&mut self) {
        self.agents.found = None;
        self.detect();
        if let Some(draft) = self.draft.as_mut() {
            draft.focus = true
        }
    }
    pub fn draw(&mut self, ui: &mut Ui, rect: Rect) -> Action {
        self.draft
            .as_mut()
            .unwrap()
            .draw(ui, rect, &mut self.target, &self.agents, &self.threads)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_executable_files_are_listed_once_in_preference_order() {
        use std::os::unix::fs::symlink;
        let root = std::env::temp_dir().join(format!("yomu-agents-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let second = root.join("other");
        std::fs::create_dir(&second).unwrap();
        std::fs::create_dir(root.join("codex")).unwrap();
        std::fs::write(root.join("claude"), "plain file").unwrap();
        symlink("/bin/sh", root.join("gemini")).unwrap();
        symlink("/bin/sh", second.join("gemini")).unwrap();
        symlink("/bin/sh", second.join("opencode")).unwrap();
        symlink("/bin/sh", root.join("cursor-agent")).unwrap();
        let found = Agents::scan(&[root.clone(), second.clone()]);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(
            found,
            vec![
                (Session::Gemini, root.join("gemini")),
                (Session::OpenCode, second.join("opencode")),
                (Session::Cursor, root.join("cursor-agent"))
            ]
        );
    }
    #[test]
    fn cached_list_supplies_default_and_keeps_selection() {
        let mut chat = Chat::default();
        chat.agents.found = Some(vec![
            (Session::Claude, "/mock/claude".into()),
            (Session::Gemini, "/mock/gemini".into()),
        ]);
        chat.detect();
        assert_eq!(chat.target, Some(Session::Claude));
        chat.target = Some(Session::Gemini);
        chat.detect();
        assert_eq!(chat.target, Some(Session::Gemini));
        assert_eq!(
            chat.agents.path(Session::Gemini),
            Some(Path::new("/mock/gemini"))
        );
        chat.rescan();
        assert_eq!(chat.agents.list(), Agents::scan(&Agents::directories()));
    }
    #[test]
    fn empty_detection_does_not_send_to_shell() {
        let (ctx, mut app) = start();
        app.chat.agents.found = Some(vec![]);
        app.chat.detect();
        frame(
            &ctx,
            &mut app,
            vec![Event::Text("hello".into()), key(Key::Enter)],
        );
        assert!(app.chat.target.is_none());
        assert_eq!(app.chat.draft.unwrap().text, "hello");
        assert!(app.sessions.iter().all(Option::is_none));
    }
    #[test]
    fn initial_prompt_stays_one_argument() {
        for agent in Session::AGENTS {
            let text = "question with spaces\nnext line";
            let args = agent.arguments(Some(text));
            assert_eq!(args.last(), Some(&text));
            assert!(!agent.arguments(None).contains(&text));
        }
    }
    fn frame(ctx: &Context, app: &mut App, events: Vec<Event>) {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(960., 700.))),
            events,
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| app.render(ctx));
    }
    fn key(key: Key) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }
    fn start() -> (Context, App) {
        let ctx = Context::default();
        let mut app = initialize(&ctx, std::env::current_dir().unwrap(), Instant::now());
        app.chat.agents.found = Some(vec![(Session::Codex, "/mock/codex".into())]);
        app.show_tree = false;
        app.source = Some(Source::File(app.root.join("lib/test.rb")));
        app.doc = Some(Doc::new("class Test\n  def run\n  end\nend".into()));
        frame(&ctx, &mut app, vec![]);
        let pos = pos2(120., 115.);
        for _ in 0..2 {
            for pressed in [true, false] {
                frame(
                    &ctx,
                    &mut app,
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
        }
        frame(&ctx, &mut app, vec![]);
        assert_eq!(app.chat.draft.as_ref().map(|d| d.row), Some(1));
        (ctx, app)
    }
    #[test]
    fn double_click_and_enter_route_to_agent() {
        let (ctx, mut app) = start();
        let file = std::env::temp_dir().join(format!("yomu-pty-{}", std::process::id()));
        let mock = terminal::Shell::fixture(ctx.clone(), &file);
        app.sessions[Session::Codex as usize] = Some(mock);
        frame(&ctx, &mut app, vec![Event::Text("Explain this".into())]);
        assert_eq!(app.chat.draft.as_ref().unwrap().text, "Explain this");
        frame(&ctx, &mut app, vec![key(Key::Enter)]);
        assert!(app.term && !app.active && app.selected == Session::Codex);
        let draft = app.chat.draft.as_ref().unwrap();
        assert_eq!(draft.row, 1);
        assert_eq!(app.chat.threads.count(&draft.location), 1);
        assert!(draft.text.is_empty());
        frame(&ctx, &mut app, vec![Event::Text("Any examples?".into())]);
        assert_eq!(app.chat.draft.as_ref().unwrap().text, "Any examples?");
        frame(&ctx, &mut app, vec![key(Key::Enter)]);
        assert_eq!(app.chat.threads.count("lib/test.rb:2"), 2);
        frame(&ctx, &mut app, vec![key(Key::Escape)]);
        assert!(app.chat.draft.is_none());
        assert!(app.sessions[Session::Shell as usize].is_none());
        let expected = "\x1b[200~[lib/test.rb:2]   def run\nExplain this\x1b[201~\r\x1b[200~[lib/test.rb:2]   def run\nAny examples?\x1b[201~\r";
        for _ in 0..100 {
            if std::fs::read_to_string(&file).unwrap_or_default() == expected {
                break;
            }
            thread::sleep(std::time::Duration::from_millis(5))
        }
        let received = std::fs::read_to_string(&file).unwrap();
        std::fs::remove_file(file).unwrap();
        assert_eq!(received, expected);
    }
    #[test]
    fn caret_is_centered_for_hint_mixed_text_and_ime() {
        for scale in [1., 2.] {
            let (ctx, mut app) = start();
            ctx.set_pixels_per_point(scale);
            ctx.style_mut(|style| style.visuals.text_cursor.blink = false);
            frame(&ctx, &mut app, vec![]);
            for events in [
                vec![],
                vec![Event::Text("GoのURL".into())],
                vec![
                    Event::Ime(ImeEvent::Enabled),
                    Event::Ime(ImeEvent::Preedit("へんかん".into())),
                ],
            ] {
                let output = ctx.run(
                    RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(960., 700.))),
                        events,
                        ..Default::default()
                    },
                    |ctx| app.render(ctx),
                );
                let caret = output.platform_output.ime.unwrap().cursor_rect;
                let field = output
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        Shape::Rect(r)
                            if r.rect.contains(caret.center())
                                && r.rect.height() >= 28.
                                && r.rect.height() <= 34. =>
                        {
                            Some(r.rect)
                        }
                        _ => None,
                    })
                    .expect("input frame");
                let line = output
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        Shape::LineSegment { points, .. }
                            if (points[0].x - caret.center().x).abs() < 0.01 =>
                        {
                            Some((points, s.clip_rect))
                        }
                        _ => None,
                    })
                    .expect("visible caret");
                assert!((caret.center().y - field.center().y).abs() < 0.51);
                assert_eq!(line.0[0].y, caret.top());
                assert_eq!(line.0[1].y, caret.bottom());
                for point in line.0 {
                    assert!(field.shrink(4.).contains(*point));
                    assert!(line.1.contains(*point));
                }
            }
        }
    }
    #[cfg(target_os = "macos")]
    #[test]
    fn command_j_toggles_terminal_without_closing_the_session() {
        let (ctx, mut app) = start();
        app.sessions[0] = Some(terminal::Shell::fixture(
            ctx.clone(),
            Path::new("/dev/null"),
        ));
        for visible in [true, false, true] {
            frame(
                &ctx,
                &mut app,
                vec![Event::Key {
                    key: Key::J,
                    modifiers: Modifiers::COMMAND | Modifiers::MAC_CMD,
                    pressed: true,
                    repeat: false,
                    physical_key: None,
                }],
            );
            assert_eq!((app.term, app.active), (visible, visible));
            assert!(app.sessions[0].is_some());
        }
    }

    #[test]
    fn terminal_only_lists_agents_with_sessions() {
        let ctx = Context::default();
        let mut app = initialize(&ctx, std::env::current_dir().unwrap(), Instant::now());
        app.sessions[0] = Some(terminal::Shell::fixture(
            ctx.clone(),
            Path::new("/dev/null"),
        ));
        app.toggle(&ctx);
        let labels = |app: &mut App| {
            ctx.run(RawInput::default(), |ctx| app.render(ctx))
                .shapes
                .into_iter()
                .filter_map(|s| match s.shape {
                    Shape::Text(t) => Some(t.galley.text().to_owned()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert!(labels(&mut app).iter().any(|s| s == "Shell"));
        assert!(!app.chat.agents.scanned());
        app.chat.agents.found = Some(vec![
            (Session::Codex, "/mock/codex".into()),
            (Session::Claude, "/mock/claude".into()),
        ]);
        assert!(!labels(&mut app)
            .iter()
            .any(|s| s == "Codex" || s == "Claude Code"));
        app.sessions[Session::Codex as usize] = Some(terminal::Shell::fixture(
            ctx.clone(),
            Path::new("/dev/null"),
        ));
        let tabs = labels(&mut app);
        assert!(tabs.iter().any(|s| s == "Codex"));
        assert!(!tabs.iter().any(|s| s == "Claude Code"));
    }

    #[test]
    fn focus_moves_between_terminal_and_thread() {
        let (ctx, mut app) = start();
        app.sessions[0] = Some(terminal::Shell::fixture(
            ctx.clone(),
            Path::new("/dev/null"),
        ));
        app.term = true;
        let switch = || Event::Key {
            key: Key::J,
            modifiers: Modifiers::COMMAND | Modifiers::SHIFT,
            pressed: true,
            repeat: false,
            physical_key: None,
        };
        frame(&ctx, &mut app, vec![switch()]);
        frame(&ctx, &mut app, vec![Event::Text("terminal".into())]);
        assert!(app.active);
        assert_eq!(app.chat.draft.as_ref().unwrap().text, "");
        frame(&ctx, &mut app, vec![switch()]);
        frame(&ctx, &mut app, vec![Event::Text("chat".into())]);
        assert!(!app.active);
        assert_eq!(app.chat.draft.unwrap().text, "chat");
    }
    #[test]
    fn thread_reopens_only_on_its_own_line() {
        let (ctx, mut app) = start();
        app.chat.draft.as_mut().unwrap().text = "Question".into();
        app.chat.sent(Session::Claude);
        app.handle_chat(&ctx, Action::Cancel);
        app.handle_chat(&ctx, Action::Open(2));
        assert!(!app.chat.draft.as_ref().unwrap().has_thread);
        app.handle_chat(&ctx, Action::Open(1));
        assert!(app.chat.draft.as_ref().unwrap().has_thread);
        let output = ctx.run(RawInput::default(), |ctx| app.render(ctx));
        assert!(output
            .shapes
            .iter()
            .any(|s| matches!(&s.shape,Shape::Text(t) if t.galley.text()=="Question")));
    }
    #[test]
    fn terminal_opening_keeps_follow_up_visible() {
        let (ctx, mut app) = start();
        app.doc = Some(Doc::new("a\n".repeat(80)));
        app.handle_chat(&ctx, Action::Open(23));
        frame(&ctx, &mut app, vec![]);
        let draft = app.chat.draft.as_mut().unwrap();
        draft.text = "hello".into();
        app.chat.sent(Session::Codex);
        let path = Path::new("/dev/null");
        app.sessions[0] = Some(terminal::Shell::fixture(ctx.clone(), &path));
        app.term = true;
        for _ in 0..4 {
            frame(&ctx, &mut app, vec![])
        }
        let input = ctx
            .read_response(Id::new(("instruction", 23usize)))
            .unwrap();

        assert!(input.has_focus());
        let shell = containers::panel::PanelState::load(&ctx, Id::new("shell")).unwrap();
        assert!(input.rect.bottom() < shell.rect.top(), "{:?}", input.rect);

        frame(&ctx, &mut app, vec![Event::Text("Next instruction".into())]);
        assert_eq!(app.chat.draft.unwrap().text, "Next instruction");
    }
    #[test]
    fn escape_cancels_and_empty_enter_stays() {
        let (ctx, mut app) = start();
        frame(&ctx, &mut app, vec![key(Key::Enter)]);
        assert!(app.chat.draft.is_some());
        frame(
            &ctx,
            &mut app,
            vec![Event::Text("test".into()), key(Key::Escape)],
        );
        assert!(app.chat.draft.is_none());
        assert!(app.sessions.iter().all(Option::is_none));
    }
    #[test]
    fn preedit_highlight_is_centered_and_hint_is_muted() {
        let (ctx, mut app) = start();
        let render = |app: &mut App, events| {
            ctx.run(
                RawInput {
                    events,
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(960., 700.))),
                    ..Default::default()
                },
                |ctx| app.render(ctx),
            )
        };
        let output = render(&mut app, vec![]);
        assert!(output.shapes.iter().any(|s|matches!(&s.shape,Shape::Text(t) if t.galley.text()=="Ask about this line…" && t.galley.job.sections[0].format.color==rgb(117,131,149))));
        let output = render(
            &mut app,
            vec![
                Event::Ime(ImeEvent::Enabled),
                Event::Ime(ImeEvent::Preedit("かんじ".into())),
            ],
        );
        let caret = output.platform_output.ime.unwrap().cursor_rect;
        let mut highlight = Rect::NOTHING;
        for shape in output.shapes {
            if let Shape::Text(t) = shape.shape {
                if t.galley.text() == "かんじ" {
                    for vertex in &t.galley.rows[0].visuals.mesh.vertices {
                        if vertex.color == palette().selection {
                            highlight.extend_with(t.pos + vertex.pos.to_vec2());
                        }
                    }
                }
            }
        }
        assert!(highlight.width() > 0.);
        assert!((highlight.center().y - caret.center().y).abs() < 0.5);
    }
    #[test]
    fn ime_commit_does_not_submit() {
        let (ctx, mut app) = start();
        frame(
            &ctx,
            &mut app,
            vec![
                Event::Ime(ImeEvent::Enabled),
                Event::Ime(ImeEvent::Preedit("せつめい".into())),
            ],
        );
        frame(
            &ctx,
            &mut app,
            vec![Event::Ime(ImeEvent::Commit("説明".into())), key(Key::Enter)],
        );
        assert_eq!(app.chat.draft.as_ref().unwrap().text, "説明");
        assert!(app.sessions.iter().all(Option::is_none));
    }
    #[test]
    fn diff_has_context_without_terminal_controls() {
        let doc = Doc::new("diff --git a/x b/x\n+abc\x1b[201~".into());
        let mut d = Draft::new(Path::new("."), &Source::Diff(true), &doc, 1);
        d.text = "test".into();
        assert_eq!(
            d.prompt(&doc),
            "[git diff --cached, line 2 · diff --git a/x b/x] +abc[201~\ntest"
        );
    }
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn latin_and_japanese_share_a_baseline() {
    for scale in [1., 2.] {
        let ctx = Context::default();
        ctx.set_pixels_per_point(scale);
        let mut app = initialize(&ctx, std::env::current_dir().unwrap(), Instant::now());
        app.needs_font = true;
        for _ in 0..2 {
            let _ = ctx.run(RawInput::default(), |ctx| app.render(ctx));
        }
        let (font, margin) = input_style(&ctx);
        assert_eq!(font.family, inline_family());
        ctx.fonts(|fonts| {
            let text = "AH日語漢あい";
            assert!(fonts.has_glyphs(&font, text));
            let galley = fonts.layout_no_wrap(text.into(), font, palette().text);
            let glyphs = &galley.rows[0].glyphs;
            for g in glyphs {
                assert_eq!(g.pos.y, glyphs[0].pos.y);
                let center =
                    g.pos.y + g.uv_rect.offset.y + g.uv_rect.size.y / 2. + margin.top as f32;
                assert!((center - 15.).abs() <= 1.);
            }
        });
    }
}
