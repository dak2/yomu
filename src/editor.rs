use super::*;
use std::{
    fs,
    io::{self, Write},
    os::unix::fs::MetadataExt,
    sync::Arc,
};
use tempfile::NamedTempFile;

const AUTO_SAVE_DELAY: std::time::Duration = std::time::Duration::from_millis(1000);

pub struct Buffer {
    save_at: Option<f64>,
    composing: bool,
    path: PathBuf,
    target: PathBuf,
    original: String,
    bom: bool,
    crlf: bool,
    pub dirty: bool,
    cached: Option<CachedLayout>,
}
struct CachedLayout {
    theme: theme::Theme,
    painted: std::ops::Range<usize>,
    anchor: Option<usize>,
    rows: usize,
    atlas: std::sync::Weak<epaint::mutex::Mutex<epaint::TextureAtlas>>,
    galley: Arc<Galley>,
}
impl Buffer {
    pub fn open(path: &Path, text: &mut String) -> Option<Self> {
        if text.len() > 512 * 1024 || text.contains('\0') {
            return None;
        }
        let target = path.canonicalize().ok()?;
        let meta = target.metadata().ok()?;
        if !meta.is_file()
            || meta.nlink() != 1
            || meta.permissions().readonly()
            || rustix::fs::access(&target, rustix::fs::Access::WRITE_OK).is_err()
        {
            return None;
        }
        let crlf = text.contains("\r\n");
        if text.contains('\r') && text.replace("\r\n", "").contains(['\r', '\n']) {
            return None;
        }
        let bom = text.starts_with('\u{feff}');
        if bom {
            text.remove(0);
        }
        if crlf {
            *text = text.replace("\r\n", "\n")
        }
        Some(Self {
            path: path.to_owned(),
            target,
            original: text.clone(),
            bom,
            crlf,
            dirty: false,
            save_at: None,
            composing: false,
            cached: None,
        })
    }
    fn encode(&self, text: &str) -> String {
        let mut output = String::with_capacity(text.len());
        if self.bom {
            output.push('\u{feff}')
        }
        if self.crlf {
            output.push_str(&text.replace('\n', "\r\n"))
        } else {
            output.push_str(text)
        }
        output
    }
    fn track_input(&mut self, ui: &Ui, response: &Response) {
        let was_composing = self.composing;
        if response.has_focus() || response.lost_focus() {
            ui.input(|input| {
                for event in &input.raw.events {
                    match event {
                        Event::Ime(ImeEvent::Preedit(text)) => self.composing = !text.is_empty(),
                        Event::Ime(ImeEvent::Commit(_) | ImeEvent::Disabled) => {
                            self.composing = false
                        }
                        _ => {}
                    }
                }
            });
        }
        if response.changed() || was_composing != self.composing {
            self.save_at = (self.dirty && !self.composing)
                .then(|| ui.input(|i| i.time) + AUTO_SAVE_DELAY.as_secs_f64());
        }
    }
    pub fn save_due(&self, ctx: &Context) -> bool {
        let Some(deadline) = self.save_at else {
            return false;
        };
        let remaining = deadline - ctx.input(|i| i.time);
        if remaining > 0. {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(remaining));
            return false;
        }
        self.dirty
    }
    pub fn save(&mut self, text: &str) -> io::Result<()> {
        self.save_at = None;
        if text == self.original {
            self.dirty = false;
            return Ok(());
        }
        if text.contains(['\0', '\r']) {
            return Err(io::Error::other(
                "Cannot save NUL or unexpected CR characters.",
            ));
        }
        let parent = self
            .target
            .parent()
            .ok_or_else(|| io::Error::other("Missing parent folder"))?;
        let mut tmp = NamedTempFile::new_in(parent)?;
        tmp.write_all(self.encode(text).as_bytes())?;
        let meta = self.target.metadata()?;
        if self.path.canonicalize()? != self.target
            || !meta.is_file()
            || meta.nlink() != 1
            || meta.permissions().readonly()
            || meta.uid() != tmp.as_file().metadata()?.uid()
            || rustix::fs::access(&self.target, rustix::fs::Access::WRITE_OK).is_err()
        {
            return Err(io::Error::other(
                "File target, owner or permissions changed. Your edits are still open.",
            ));
        }
        let expected = self.encode(&self.original);
        if meta.len() != expected.len() as u64 || fs::read(&self.target)? != expected.as_bytes() {
            return Err(io::Error::other(
                "File changed on disk. Copy your edits before reloading.",
            ));
        }
        tmp.as_file().set_permissions(meta.permissions())?;
        tmp.as_file().sync_all()?;
        tmp.persist(&self.target).map_err(|e| e.error)?;
        self.original = text.into();
        self.dirty = false;
        Ok(())
    }
    fn layout(
        &mut self,
        ui: &Ui,
        text: &str,
        anchor: Option<usize>,
        rows: usize,
        hash: bool,
        viewport: Rect,
    ) -> Arc<Galley> {
        let line_height = 21.;
        let scale = ui.ctx().pixels_per_point();
        let row_height = (line_height * scale).round() / scale;
        let first = (viewport.top() / row_height).floor() as usize;
        let last = (viewport.bottom() / row_height).ceil() as usize;
        let visible = first.saturating_sub(rows)..last + 1;
        let painted = visible.start.saturating_sub(32)..visible.end + 32;
        let atlas = ui.fonts(|f| Arc::downgrade(&f.texture_atlas()));
        if let Some(cache) = &self.cached {
            if cache.theme == theme::current()
                && cache.painted.start <= visible.start
                && cache.painted.end >= visible.end
                && cache.anchor == anchor
                && cache.rows == rows
                && cache.atlas.ptr_eq(&atlas)
                && cache.galley.text() == text
            {
                return cache.galley.clone();
            }
        }
        self.cached = None;
        let galley = ui.fonts(|f| {
            let fonts = &mut f.lock().fonts;
            let format = TextFormat {
                font_id: crate::code_font(),
                color: palette().text,
                line_height: Some(line_height),
                ..Default::default()
            };
            let job = text::LayoutJob::single_section(text.to_owned(), format.clone());
            let mut g = Galley {
                job: Arc::new(job),
                rows: Vec::with_capacity(text.matches('\n').count() + 1),
                elided: false,
                rect: Rect::ZERO,
                mesh_bounds: Rect::NOTHING,
                num_vertices: 0,
                num_indices: 0,
                pixels_per_point: fonts.pixels_per_point(),
            };
            let mut lines = text.split('\n').peekable();
            let mut y = 0.;
            while let Some(line) = lines.next() {
                let i = g.rows.len();
                let show = painted.contains(&i);
                let mut line_job = if show && !line.is_empty() {
                    document::layout(line, hash)
                } else {
                    text::LayoutJob::single_section(line.to_owned(), format.clone())
                };
                line_job.first_row_min_height = line_height;
                for section in &mut line_job.sections {
                    section.format.line_height = Some(line_height);
                }
                let mut row = epaint::text::layout(fonts, Arc::new(line_job))
                    .rows
                    .pop()
                    .unwrap();
                let offset = vec2(0., y);
                row.ends_with_newline = lines.peek().is_some();
                row.rect = row.rect.translate(offset);
                row.section_index_at_start = 0;
                row.glyphs.shrink_to_fit();
                for glyph in &mut row.glyphs {
                    glyph.pos += offset;
                    glyph.section_index = 0;
                }
                if show {
                    let visuals = &mut row.visuals;
                    visuals.mesh_bounds = visuals.mesh_bounds.translate(offset);
                    for vertex in &mut visuals.mesh.vertices {
                        vertex.pos += offset;
                    }
                    g.mesh_bounds = g.mesh_bounds.union(visuals.mesh_bounds);
                    g.num_vertices += visuals.mesh.vertices.len();
                    g.num_indices += visuals.mesh.indices.len();
                } else {
                    row.visuals = Default::default();
                }
                y = row.rect.bottom();
                if anchor == Some(i) {
                    y += rows as f32 * line_height;
                }
                g.rect.max.x = g.rect.max.x.max(row.rect.right());
                g.rows.push(row);
            }
            g.rect.max.y = y;
            Arc::new(g)
        });
        self.cached = Some(CachedLayout {
            theme: theme::current(),
            painted,
            anchor,
            rows,
            atlas,
            galley: galley.clone(),
        });
        galley
    }
}

pub fn draw(ui: &mut Ui, doc: &mut Doc, id: u64, chat: &mut Chat, hash: bool) -> Action {
    let width = ui.available_width();
    let height = ui.available_height();
    let left = ui.available_rect_before_wrap().left();
    let draft = chat.draft.as_ref().filter(|d| !d.is_diff);
    let anchor = draft.map(|d| d.row);
    let extra = draft.map_or(0, |d| d.rows(height));
    let buffer = doc.buffer.as_mut().unwrap();
    let mut action = Action::None;
    let mut scroll = ScrollArea::both()
        .id_salt(id)
        .auto_shrink([false, false])
        .drag_to_scroll(false);
    if let Some(d) = draft.filter(|d| d.focus) {
        let key = ui.make_persistent_id(Id::new(id));
        let old = scroll_area::State::load(ui.ctx(), key)
            .unwrap_or_default()
            .offset
            .y;
        let top = d.row as f32 * 21.;
        scroll = scroll.vertical_scroll_offset(
            old.min(top)
                .max(top + (extra + 1) as f32 * 21. + 6. - height)
                .max(0.),
        );
    }
    if let Some(jump) = doc.jump.take() {
        let scale = ui.ctx().pixels_per_point();
        let line_height = (21. * scale).round() / scale;
        let row = jump.row
            + if anchor.is_some_and(|a| a < jump.row) {
                extra
            } else {
                0
            };
        let start = doc.text[..jump.bytes.start].chars().count();
        let end = start + doc.text[jump.bytes.clone()].chars().count();
        let field = Id::new(("file", id));
        let mut state = TextEdit::load_state(ui.ctx(), field).unwrap_or_default();
        state.cursor.set_char_range(Some(text::CCursorRange::two(
            text::CCursor::new(start),
            text::CCursor::new(end),
        )));
        state.store(ui.ctx(), field);
        ui.memory_mut(|m| m.request_focus(field));
        let x = ui.fonts(|f| {
            f.layout_no_wrap(
                doc.text[doc.lines[jump.row]..jump.bytes.end].into(),
                code_font(),
                palette().text,
            )
            .size()
            .x
        });
        scroll = scroll.scroll_offset(vec2(
            if x + 96. > width {
                (x + 70. - width * 0.75).max(0.)
            } else {
                0.
            },
            (row as f32 * line_height - height * 0.35).max(0.),
        ));
    }
    scroll.show_viewport(ui, |ui, viewport| {
        let origin = ui.cursor().min;
        let mut edit = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(
            origin + vec2(70., 0.),
            vec2((width - 72.).max(60.), height),
        )));
        let mut layouter =
            |ui: &Ui, text: &str, _: f32| buffer.layout(ui, text, anchor, extra, hash, viewport);
        let output = TextEdit::multiline(&mut doc.text)
            .code_editor()
            .font(crate::code_font())
            .frame(false)
            .id(Id::new(("file", id)))
            .margin(Margin::ZERO)
            .cursor_at_end(false)
            .desired_width(f32::INFINITY)
            .desired_rows(1)
            .layouter(&mut layouter)
            .show(&mut edit);
        let g = &output.galley;
        if let Some(pointer) = output
            .response
            .interact_pointer_pos()
            .filter(|_| output.response.secondary_clicked())
        {
            ui.ctx().data_mut(|d| {
                d.insert_temp(
                    output.response.id.with("menu-row"),
                    g.cursor_from_pos(pointer - output.galley_pos).rcursor.row,
                )
            });
        }
        output.response.context_menu(|menu| {
            let row = menu
                .ctx()
                .data(|d| d.get_temp::<usize>(output.response.id.with("menu-row")))
                .unwrap_or(0)
                .min(doc.lines.len() - 1);
            if menu.button("Ask about this line").clicked() {
                action = Action::Open(row);
                menu.close_menu();
            }
            if menu.button("Copy line").clicked() {
                let start = doc.lines[row];
                let end = doc.lines.get(row + 1).copied().unwrap_or(doc.text.len());
                menu.ctx()
                    .copy_text(doc.text[start..end].trim_end_matches('\n').to_owned());
                menu.close_menu();
            }
        });
        ui.allocate_space(vec2((72. + g.size().x).max(width), g.size().y.max(21.)));
        if output.response.changed() {
            buffer.dirty = doc.text != buffer.original;
            doc.lines.clear();
            doc.lines.push(0);
            doc.lines
                .extend(doc.text.match_indices('\n').map(|(i, _)| i + 1));
            if anchor.is_some_and(|row| {
                row >= doc.lines.len()
                    || output
                        .cursor_range
                        .is_some_and(|c| c.primary.rcursor.row < row)
            }) {
                action = Action::Cancel;
            }
        }
        buffer.track_input(ui, &output.response);
        let first = g.rows.partition_point(|r| r.rect.bottom() < viewport.top());
        for (i, row) in g
            .rows
            .iter()
            .enumerate()
            .skip(first)
            .take_while(|(_, r)| r.rect.top() < viewport.bottom())
        {
            let gutter = Rect::from_min_size(
                pos2(left, origin.y + row.rect.top()),
                vec2(64., row.rect.height()),
            );
            let hit = ui.interact(gutter, ui.id().with(("line", i)), Sense::click());
            ui.painter().rect_filled(
                gutter,
                0.,
                if anchor == Some(i) {
                    palette().surface
                } else {
                    palette().bg
                },
            );
            ui.painter().text(
                gutter.right_center() - vec2(14., 0.),
                Align2::RIGHT_CENTER,
                i + 1,
                FontId::monospace(12.),
                if hit.hovered() || anchor == Some(i) {
                    palette().accent
                } else {
                    palette().muted
                },
            );
            if hit
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text("Ask about this line")
                .clicked()
            {
                action = Action::Open(i)
            }
        }
        if let Some(row) = anchor.and_then(|i| g.rows.get(i)) {
            let indent = if width > 470. { 64. } else { 6. };
            let rect = Rect::from_min_size(
                pos2(left + indent, origin.y + row.rect.bottom() + 3.),
                vec2((width - indent - 10.).min(760.), extra as f32 * 21. - 6.),
            );
            if ui.is_rect_visible(rect) && action == Action::None {
                action = chat.draw(ui, rect);
            }
        }
    });
    action
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};
    fn setup(bytes: &[u8]) -> (tempfile::TempDir, Context, App, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("file.rb");
        fs::write(&path, bytes).unwrap();
        let ctx = Context::default();
        let mut app = initialize(&ctx, path.clone(), Instant::now());
        app.doc = Some(app.pending.take().unwrap().recv().unwrap());
        app.show_tree = false;
        frame(&ctx, &mut app, vec![]);
        (temp, ctx, app, path)
    }
    fn frame(ctx: &Context, app: &mut App, events: Vec<Event>) -> FullOutput {
        ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(940., 670.))),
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
            pressed: true,
            repeat: false,
            physical_key: None,
        }
    }
    fn click(ctx: &Context, app: &mut App, pos: Pos2) {
        for pressed in [true, false] {
            frame(
                ctx,
                app,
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
    #[test]
    fn click_type_undo_redo_save() {
        let (_dir, ctx, mut app, path) = setup(b"one\ntwo\n");
        click(&ctx, &mut app, pos2(150., 121.));
        frame(&ctx, &mut app, vec![Event::Text("日本語".into())]);
        assert_eq!(app.doc.as_ref().unwrap().text, "one\ntwo日本語\n");
        assert!(app.dirty());
        assert_eq!(fs::read_to_string(&path).unwrap(), "one\ntwo\n");
        frame(&ctx, &mut app, vec![key(Key::Z, Modifiers::COMMAND)]);
        assert!(!app.dirty());
        frame(
            &ctx,
            &mut app,
            vec![key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT)],
        );
        assert!(app.dirty());
        frame(&ctx, &mut app, vec![key(Key::S, Modifiers::COMMAND)]);
        assert_eq!(fs::read_to_string(&path).unwrap(), "one\ntwo日本語\n");
        assert!(!app.dirty());
    }
    #[test]
    fn gutter_chat_does_not_type_in_document() {
        let (_dir, ctx, mut app, _) = setup(b"abc\nsecond\nthird");
        click(&ctx, &mut app, pos2(42., 121.));
        frame(&ctx, &mut app, vec![]);
        frame(&ctx, &mut app, vec![Event::Text("test".into())]);
        let d = app.chat.draft.as_ref().unwrap();
        assert_eq!((d.row, d.text.as_str()), (1, "test"));
        assert!(!app.dirty());
        assert_eq!(app.doc.as_ref().unwrap().text, "abc\nsecond\nthird");
    }
    #[test]
    fn empty_file_and_unsaved_navigation() {
        let (_dir, ctx, mut app, path) = setup(b"");
        click(&ctx, &mut app, pos2(90., 99.));
        frame(
            &ctx,
            &mut app,
            vec![
                Event::Text("abc".into()),
                key(Key::Enter, Modifiers::NONE),
                Event::Text("xyz".into()),
            ],
        );
        assert_eq!(app.doc.as_ref().unwrap().text, "abc\nxyz");
        app.load(&ctx, Source::File(path.with_file_name("other")));
        assert!(matches!(app.confirm, Some(Navigate::Load(_))));
        assert!(app.pending.is_none());
        assert!(app.save(&ctx));
        assert_eq!(fs::read_to_string(path).unwrap(), "abc\nxyz");
    }
    #[test]
    fn diff_and_staged_keep_unsaved_edits_and_undo_history() {
        let (_dir, ctx, mut app, path) = setup(b"one");
        click(&ctx, &mut app, pos2(130., 99.));
        frame(&ctx, &mut app, vec![Event::Text("!".into())]);
        let version = app.version;
        for staged in [false, true] {
            app.load(&ctx, Source::Diff(staged));
            let pane = app.diff.as_mut().unwrap();
            assert_eq!(pane.staged, staged);
            pane.pending = None;
            pane.doc = Some(Doc::new("No changes to tracked files".into()));
            let output = frame(&ctx, &mut app, vec![]);
            let position = |text: &str| {
                output.shapes.iter().find_map(|s| match &s.shape {
                    Shape::Text(t) if t.galley.text() == text => Some(t.pos.x),
                    _ => None,
                })
            };
            assert!(position("● file.rb").unwrap() < 376.);
            assert!(position("No changes to tracked files").unwrap() > 376.);
            assert!(position("Save").is_none() && position("Unified").is_none());
            assert_eq!(app.version, version);
            assert!(app.confirm.is_none());
            assert_eq!(app.doc.as_ref().unwrap().text, "one!");
            assert_eq!(fs::read_to_string(&path).unwrap(), "one");
        }
        app.close_diff();
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, pos2(140., 99.));
        frame(&ctx, &mut app, vec![key(Key::Z, Modifiers::COMMAND)]);
        assert!(!app.dirty());
        assert_eq!(app.doc.as_ref().unwrap().text, "one");
    }

    #[test]
    fn saving_refreshes_the_open_working_tree_diff() {
        let (dir, ctx, mut app, path) = setup(b"one");
        let git = |args: &[&str]| {
            assert!(std::process::Command::new("git")
                .current_dir(dir.path())
                .args(args)
                .output()
                .unwrap()
                .status
                .success())
        };
        git(&["init", "-q"]);
        git(&["add", "file.rb"]);
        app.load(&ctx, Source::Diff(false));
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, pos2(130., 99.));
        frame(&ctx, &mut app, vec![Event::Text("!".into())]);
        frame(&ctx, &mut app, vec![key(Key::S, Modifiers::COMMAND)]);
        assert_eq!(fs::read_to_string(path).unwrap(), "one!");
        let pane = app.diff.as_mut().unwrap();
        let doc = pane.pending.take().unwrap().recv().unwrap();
        assert!(doc.text.contains("+one!"));
        assert!(doc.comparison.is_some());
    }

    fn at(ctx: &Context, app: &mut App, ms: u64, events: Vec<Event>) {
        let _ = ctx.run(
            RawInput {
                time: Some(ms as f64 / 1000.),
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(940., 670.))),
                events,
                ..Default::default()
            },
            |ctx| app.render(ctx),
        );
    }
    #[test]
    fn autosave_waits_one_second_after_the_last_edit() {
        let (_dir, ctx, mut app, path) = setup(b"one");
        click(&ctx, &mut app, pos2(130., 99.));
        at(&ctx, &mut app, 1000, vec![Event::Text("!".into())]);
        at(&ctx, &mut app, 1750, vec![Event::Text("?".into())]);
        at(&ctx, &mut app, 2749, vec![]);
        assert_eq!(fs::read_to_string(&path).unwrap(), "one");
        at(&ctx, &mut app, 2750, vec![]);
        assert_eq!(fs::read_to_string(&path).unwrap(), "one!?");
        assert!(!app.dirty());
    }
    #[test]
    fn autosave_waits_for_ime_commit() {
        let (_dir, ctx, mut app, path) = setup(b"");
        click(&ctx, &mut app, pos2(90., 99.));
        at(
            &ctx,
            &mut app,
            1000,
            vec![
                Event::Ime(ImeEvent::Enabled),
                Event::Ime(ImeEvent::Preedit("にほん".into())),
            ],
        );
        assert!(app.dirty());
        at(&ctx, &mut app, 3000, vec![]);
        assert_eq!(fs::read_to_string(&path).unwrap(), "");
        at(
            &ctx,
            &mut app,
            4000,
            vec![Event::Ime(ImeEvent::Commit("日本".into()))],
        );
        at(&ctx, &mut app, 5000, vec![]);
        assert_eq!(fs::read_to_string(&path).unwrap(), "日本");
    }
    #[test]
    fn autosave_preserves_external_changes_and_stops_retrying() {
        let (_dir, ctx, mut app, path) = setup(b"one");
        click(&ctx, &mut app, pos2(130., 99.));
        at(&ctx, &mut app, 1000, vec![Event::Text("!".into())]);
        fs::write(&path, "external").unwrap();
        at(&ctx, &mut app, 2000, vec![]);
        assert!(app.error.contains("changed on disk"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "external");
        assert!(app.dirty());
        app.error.clear();
        at(&ctx, &mut app, 5000, vec![]);
        assert!(app.error.is_empty());
    }
    #[test]
    fn terminal_tabs_keep_separate_shells_across_panel_toggles() {
        let (_dir, ctx, mut app, _path) = setup(b"one");
        app.sessions[0] = Some(terminal::Shell::simulated(ctx.clone(), "cat"));
        app.term = true;
        let position = |output: &FullOutput, label: &str| {
            output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    Shape::Text(t) if t.galley.text() == label => {
                        Some(t.pos + t.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .unwrap()
        };
        frame(&ctx, &mut app, vec![]);
        let output = frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, position(&output, "+"));
        assert_eq!(app.selected_shell, Some(2));
        app.toggle(&ctx);
        assert!(!app.term);
        app.toggle(&ctx);
        assert!(app.term && app.active);
        let output = frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, position(&output, "Shell"));
        assert_eq!(app.selected_shell, None);
        let output = frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, position(&output, "Shell 2"));
        assert_eq!(app.selected_shell, Some(2));
        assert!(app.sessions[0].is_some());
        assert_eq!(app.shells.len(), 1);
        let close = position(&output, "×");
        let label_end = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == "Shell 2" => Some(t.pos.x + t.galley.size().x),
                _ => None,
            })
            .unwrap();
        assert!((10.0..=15.0).contains(&(close.x - label_end)));
        click(&ctx, &mut app, close);
        assert_eq!(app.close_shell, Some(2));
    }

    #[test]
    fn external_write_preserves_both_versions() {
        let (_dir, ctx, mut app, path) = setup(b"old");
        click(&ctx, &mut app, pos2(150., 99.));
        frame(&ctx, &mut app, vec![Event::Text("!".into())]);
        fs::write(&path, "new").unwrap();
        assert!(!app.save(&ctx));
        assert!(app.dirty());
        assert_eq!(app.doc.as_ref().unwrap().text, "old!");
        assert_eq!(fs::read_to_string(path).unwrap(), "new");
    }
    #[test]
    fn symlink_bom_crlf_and_executable_mode_survive() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("run");
        let link = dir.path().join("script");
        fs::write(&path, "\u{feff}one\r\ntwo\r\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        symlink(&path, &link).unwrap();
        let mut doc = Doc::read(dir.path(), &Source::File(link.clone())).unwrap();
        assert_eq!(doc.text, "one\ntwo\n");
        doc.buffer.as_mut().unwrap().save("three\nfour\n").unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "\u{feff}three\r\nfour\r\n"
        );
        assert!(link.is_symlink());
        assert_eq!(path.metadata().unwrap().mode() & 0o777, 0o755);
    }
    #[test]
    fn closing_with_edits_waits_for_a_decision() {
        let (_dir, ctx, mut app, path) = setup(b"abc");
        click(&ctx, &mut app, pos2(150., 99.));
        frame(&ctx, &mut app, vec![Event::Text("!".into())]);
        let mut input = RawInput::default();
        input
            .viewports
            .get_mut(&ViewportId::ROOT)
            .unwrap()
            .events
            .push(ViewportEvent::Close);
        let output = ctx.run(input, |ctx| app.render(ctx));
        assert!(output.viewport_output[&ViewportId::ROOT]
            .commands
            .iter()
            .any(|v| matches!(v, ViewportCommand::CancelClose)));
        assert!(matches!(app.confirm, Some(Navigate::Close)));
        frame(&ctx, &mut app, vec![key(Key::Escape, Modifiers::NONE)]);
        assert!(app.confirm.is_none() && app.dirty());
        assert_eq!(fs::read_to_string(path).unwrap(), "abc");
    }
    #[test]
    fn scrolling_moves_the_mesh_window_and_preserves_unicode_cursor_positions() {
        let text = "let value = \"日本語\";\n".repeat(1000);
        let (_dir, ctx, mut app, _) = setup(text.as_bytes());
        let buffer = app.doc.as_mut().unwrap().buffer.as_mut().unwrap();
        let first = &buffer.cached.as_ref().unwrap().galley;
        assert!(!first.rows[0].visuals.mesh.vertices.is_empty());
        assert!(first.rows[900].visuals.mesh.vertices.is_empty());
        let index = text.lines().next().unwrap().chars().count() + 1;
        let cursor = first.from_ccursor(text::CCursor::new(900 * index + 2));
        assert_eq!(cursor.rcursor.row, 900);
        let _ = ctx.run(RawInput::default(), |ctx| {
            CentralPanel::default().show(ctx, |ui| {
                let viewport = Rect::from_min_size(pos2(0., 900. * 21.), vec2(800., 400.));
                let scrolled = buffer.layout(ui, &text, None, 0, false, viewport);
                assert!(scrolled.rows[0].visuals.mesh.vertices.is_empty());
                assert!(!scrolled.rows[900].visuals.mesh.vertices.is_empty());
                assert_eq!(
                    scrolled.from_ccursor(cursor.ccursor).rcursor,
                    cursor.rcursor
                );
                assert_eq!(scrolled.rows.len(), 1001);
                assert!(
                    scrolled
                        .rows
                        .iter()
                        .filter(|r| !r.visuals.mesh.vertices.is_empty())
                        .count()
                        < 100
                );
            });
        });
    }
    #[test]
    fn font_change_rebuilds_cached_layout() {
        let (_dir, ctx, mut app, _) = setup(b"sample");
        let before = app
            .doc
            .as_ref()
            .unwrap()
            .buffer
            .as_ref()
            .unwrap()
            .cached
            .as_ref()
            .unwrap()
            .galley
            .clone();
        ctx.set_pixels_per_point(2.);
        frame(&ctx, &mut app, vec![]);
        let after = &app
            .doc
            .as_ref()
            .unwrap()
            .buffer
            .as_ref()
            .unwrap()
            .cached
            .as_ref()
            .unwrap()
            .galley;
        assert!(!Arc::ptr_eq(&before, after));
        assert_eq!(after.pixels_per_point, 2.);
    }
    #[test]
    fn switching_to_midnight_recolors_the_open_document() {
        let (_dir, ctx, mut app, _) = setup(b"sample");
        app.theme = theme::Theme::Midnight;
        app.theme.apply(&ctx);
        frame(&ctx, &mut app, vec![]);
        let doc = app.doc.as_ref().unwrap();
        let layout = doc.buffer.as_ref().unwrap().cached.as_ref().unwrap();
        assert_eq!(layout.theme, theme::Theme::Midnight);
        assert_eq!(
            layout.galley.job.sections[0].format.color,
            rgb(219, 230, 253)
        );
        assert_eq!(doc.text, "sample");
        assert!(!doc.dirty());
    }
    #[test]
    fn rejects_previews() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("binary");
        for data in [&b"\xff"[..], b"a\0b", b"abc\r\ndef\n"] {
            fs::write(&path, data).unwrap();
            assert!(Doc::read(dir.path(), &Source::File(path.clone()))
                .unwrap()
                .buffer
                .is_none());
        }
    }
}
