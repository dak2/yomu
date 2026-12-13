use super::*;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Line {
    raw: u32,
    number: u32,
}
#[derive(Debug)]
enum Row {
    Header(usize),
    Pair([Option<Line>; 2]),
}
#[derive(Default)]
pub struct Index {
    rows: Vec<Row>,
    columns: [usize; 2],
}
fn hunk(s: &str) -> Option<[u32; 2]> {
    let mut parts = s.strip_prefix("@@ ")?.split_whitespace();
    let old = parts
        .next()?
        .strip_prefix('-')?
        .split(',')
        .next()?
        .parse()
        .ok()?;
    let new = parts
        .next()?
        .strip_prefix('+')?
        .split(',')
        .next()?
        .parse()
        .ok()?;
    (parts.next()? == "@@").then_some([old, new])
}
impl Index {
    pub fn parse(doc: &Doc) -> Self {
        let mut index = Self::default();
        let mut numbers: Option<[u32; 2]> = None;
        let mut pending = [Vec::new(), Vec::new()];
        for raw in 0..doc.lines.len() {
            let s = doc.line(raw);
            if s.is_empty() && raw + 1 == doc.lines.len() {
                break;
            }
            if let Some(ref mut n) = numbers {
                let mut width = None;
                let mut make = |side: usize| {
                    let number = n[side];
                    n[side] = number.saturating_add(1);
                    let len = *width.get_or_insert_with(|| {
                        s[1..]
                            .chars()
                            .take(4096)
                            .map(|c| {
                                if c == '\t' {
                                    4
                                } else if c.is_ascii() {
                                    1
                                } else {
                                    2
                                }
                            })
                            .sum()
                    });
                    index.columns[side] = index.columns[side].max(len);
                    Line {
                        raw: raw as u32,
                        number,
                    }
                };
                match s.as_bytes().first() {
                    Some(b'-') => {
                        pending[0].push(make(0));
                        continue;
                    }
                    Some(b'+') => {
                        pending[1].push(make(1));
                        continue;
                    }
                    Some(b' ') => {
                        let pair = [Some(make(0)), Some(make(1))];
                        index.flush(&mut pending);
                        index.rows.push(Row::Pair(pair));
                        continue;
                    }
                    Some(b'\\') => continue,
                    _ => {}
                }
            }
            index.flush(&mut pending);
            numbers = hunk(s);
            if s.starts_with("index ") || s.starts_with("--- ") || s.starts_with("+++ ") {
                continue;
            }
            index.rows.push(Row::Header(raw));
        }
        index.flush(&mut pending);
        index
    }
    fn flush(&mut self, pending: &mut [Vec<Line>; 2]) {
        let [removed, added] = pending;
        for i in 0..removed.len().max(added.len()) {
            self.rows
                .push(Row::Pair([removed.get(i).copied(), added.get(i).copied()]));
        }
        removed.clear();
        added.clear();
    }
    pub fn len(&self) -> usize {
        self.rows.len()
    }
    pub fn position(&self, raw: usize) -> Option<usize> {
        self.rows.iter().position(|row| match row {
            Row::Header(i) => *i == raw,
            Row::Pair(pair) => pair.iter().flatten().any(|l| l.raw as usize == raw),
        })
    }
}

pub struct Pane {
    pub staged: bool,
    pub doc: Option<Doc>,
    pub pending: Option<Receiver<Doc>>,
    pub view: View,
}
impl Pane {
    pub fn new(staged: bool) -> Self {
        Self {
            staged,
            doc: None,
            pending: None,
            view: View::default(),
        }
    }
}

pub struct View {
    ratio: f32,
}
impl Default for View {
    fn default() -> Self {
        Self { ratio: 0.5 }
    }
}
impl View {
    pub fn editor_divider() -> Self {
        Self { ratio: 0.4 }
    }
    pub fn workspace(&mut self, ui: &mut Ui, bounds: Rect) -> (Rect, Rect) {
        self.resize(ui, bounds, ui.id().with("workspace-divider"));
        let x = bounds.left() + self.ratio * bounds.width();
        (bounds.with_max_x(x - 4.), bounds.with_min_x(x + 4.))
    }
    fn resize(&mut self, ui: &mut Ui, bounds: Rect, id: Id) {
        let x = bounds.left() + self.ratio * bounds.width();
        let grip = Rect::from_center_size(pos2(x, bounds.center().y), vec2(9., bounds.height()));
        let drag = ui
            .interact(grip, id, Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::ResizeHorizontal);
        let color = if drag.hovered() || drag.dragged() {
            palette().accent
        } else {
            palette().border
        };
        ui.painter()
            .vline(x, bounds.y_range(), Stroke::new(1_f32, color));
        if drag.double_clicked() {
            self.ratio = 0.5;
        } else if drag.dragged() {
            if let Some(pos) = drag.interact_pointer_pos() {
                let min = (115. / bounds.width()).min(0.45);
                self.ratio = ((pos.x - bounds.left()) / bounds.width()).clamp(min, 1. - min);
            }
        }
    }
    pub fn header(&mut self, ui: &mut Ui, staged: bool) {
        let (bounds, _) = ui.allocate_exact_size(vec2(ui.available_width(), 29.), Sense::hover());
        let cut = bounds.left() + self.ratio * bounds.width();
        let labels = if staged {
            ["Before · HEAD", "After · Index"]
        } else {
            ["Before · Index", "After · Working tree"]
        };
        for (side, r) in [bounds.with_max_x(cut), bounds.with_min_x(cut)]
            .into_iter()
            .enumerate()
        {
            let p = ui.painter_at(r);
            p.rect_filled(r, 0., palette().panel);
            p.text(
                r.left_center() + vec2(12., 0.),
                Align2::LEFT_CENTER,
                labels[side],
                FontId::proportional(13.),
                if side == 0 {
                    palette().red
                } else {
                    palette().added
                },
            );
        }
        self.resize(ui, bounds, ui.id().with("split-handle"));
        ui.painter().hline(
            bounds.x_range(),
            bounds.bottom(),
            Stroke::new(1_f32, palette().border),
        );
    }
    pub fn row(
        &mut self,
        ui: &mut Ui,
        doc: &Doc,
        i: usize,
        area: Rect,
        anchor: Option<usize>,
    ) -> Action {
        let index = doc.comparison.as_ref().unwrap();
        let cut = area.left() + area.width() * self.ratio;
        let halves = [area.with_max_x(cut), area.with_min_x(cut)];
        let font = crate::code_font();
        let advance = ui.fonts(|f| f.glyph_width(&font, 'M'));
        let overflow = (0..2)
            .map(|k| index.columns[k] as f32 * advance + 86. - halves[k].width())
            .fold(0., f32::max);
        let (slot, _) = ui.allocate_exact_size(vec2(area.width() + overflow, 21.), Sense::hover());
        let dx = (area.left() - slot.left()).max(0.);
        let r = Rect::from_min_size(pos2(area.left(), slot.top()), vec2(area.width(), 21.));
        let mut action = Action::None;
        match &index.rows[i] {
            Row::Header(raw) => {
                let line = doc.line(*raw);
                let (title, color, fill) = if let Some(paths) = line.strip_prefix("diff --git ") {
                    let path = paths
                        .split_once(" b/")
                        .and_then(|(a, b)| (a.strip_prefix("a/") == Some(b)).then_some(b))
                        .unwrap_or(paths);
                    (path, palette().accent, palette().surface)
                } else if line.starts_with("@@ ") {
                    (line, palette().blue, palette().surface)
                } else {
                    (line, palette().muted, palette().panel)
                };
                let p = ui.painter_at(r);
                p.rect_filled(r, 0., fill);
                p.text(
                    r.left_center() + vec2(12., 0.),
                    Align2::LEFT_CENTER,
                    title,
                    FontId::monospace(12.),
                    color,
                );
                ui.interact(r, ui.id().with(("meta", i)), Sense::hover())
                    .on_hover_text(line);
            }
            Row::Pair(pair) => {
                for (side, half) in halves.iter().enumerate() {
                    let cell = Rect::from_x_y_ranges(half.x_range(), r.y_range());
                    let p = ui.painter_at(cell);
                    let Some(line) = pair[side] else {
                        p.rect_filled(cell, 0., palette().panel);
                        continue;
                    };
                    let raw = line.raw as usize;
                    let source = doc.line(raw);
                    let content = &source[1..];
                    let (fg, bg, mark) = match source.as_bytes()[0] {
                        b'-' => (palette().red, palette().removed_bg, "−"),
                        b'+' => (palette().added, palette().added_bg, "+"),
                        _ => (palette().text, palette().bg, ""),
                    };
                    let hit = ui.interact(
                        cell.shrink2(vec2(4., 0.)),
                        ui.id().with(("diff", raw, side)),
                        Sense::click(),
                    );
                    let gutter = if line.number < 10000 { 56. } else { 77. };
                    p.rect_filled(
                        cell,
                        0.,
                        if anchor == Some(raw) {
                            palette().selection
                        } else if hit.hovered() && mark.is_empty() {
                            palette().panel
                        } else {
                            bg
                        },
                    );
                    p.text(
                        cell.left_center() + vec2(gutter - 18., 0.),
                        Align2::RIGHT_CENTER,
                        line.number,
                        FontId::monospace(12.),
                        palette().muted,
                    );
                    p.text(
                        cell.left_center() + vec2(gutter - 8., 0.),
                        Align2::CENTER_CENTER,
                        mark,
                        FontId::monospace(12.),
                        fg,
                    );
                    let end = content
                        .char_indices()
                        .nth(4096)
                        .map_or(content.len(), |(n, _)| n);
                    let mut s = content[..end].replace('\t', "    ");
                    if end < content.len() {
                        s.push('…')
                    }
                    if raw + 1 < doc.lines.len() && doc.line(raw + 1).starts_with("\\ ") {
                        s.push_str("   [No newline]");
                    }
                    p.with_clip_rect(cell.with_min_x(cell.left() + gutter))
                        .text(
                            cell.left_center() + vec2(gutter + 3. - dx, 0.),
                            Align2::LEFT_CENTER,
                            s,
                            font.clone(),
                            fg,
                        );
                    if hit.double_clicked()
                        || hit.clicked()
                            && hit
                                .interact_pointer_pos()
                                .is_some_and(|pt| pt.x < cell.left() + gutter)
                    {
                        action = Action::Open(raw)
                    }
                    hit.context_menu(|ui| {
                        if ui.button("Ask about this line").clicked() {
                            action = Action::Open(raw);
                            ui.close_menu();
                        }
                        if ui.button("Copy line").clicked() {
                            ui.ctx().copy_text(content.into());
                            ui.close_menu();
                        }
                    });
                }
                self.resize(ui, r, ui.id().with(("divider", i)));
            }
        }
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comparison(text: &str) -> Doc {
        let mut doc = Doc::new(text.into());
        doc.comparison = Some(Index::parse(&doc));
        doc
    }

    #[test]
    fn unequal_replacements_leave_space_and_realign_context() {
        let doc = comparison("@@ -8,4 +10,3 @@\n-old\n-extra\n+new\n same\n-last\n+end\n");
        let index = doc.comparison.unwrap();
        let pairs: Vec<_> = index
            .rows
            .iter()
            .filter_map(|r| match r {
                Row::Pair(pair) => Some(pair.map(|l| l.map(|l| l.number))),
                _ => None,
            })
            .collect();
        assert_eq!(
            pairs,
            [
                [Some(8), Some(10)],
                [Some(9), None],
                [Some(10), Some(11)],
                [Some(11), Some(12)]
            ]
        );
        assert_eq!(index.position(1), index.position(3));
    }

    #[test]
    fn additions_and_deletions_stay_in_their_own_files() {
        let doc = comparison("diff --git a/a b/a\n@@ -1 +0,0 @@\n--- body\n\\ No newline at end of file\ndiff --git a/b b/b\n--- /dev/null\n+++ b/b\n@@ -0,0 +1 @@\n+++ body\n");
        let index = doc.comparison.unwrap();
        assert_eq!(index.len(), 6);
        assert!(matches!(
            index.rows[2],
            Row::Pair([Some(Line { raw: 2, number: 1 }), None])
        ));
        assert!(matches!(
            index.rows[5],
            Row::Pair([None, Some(Line { raw: 8, number: 1 })])
        ));
    }

    fn point(output: &FullOutput, label: &str) -> Pos2 {
        output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == label => Some(t.pos + t.galley.size() * 0.5),
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing {label}"))
    }

    #[test]
    fn either_gutter_opens_its_own_diff_line() {
        for (x, raw) in [(30., 1), (510., 2)] {
            let ctx = Context::default();
            let mut app = initialize(&ctx, std::env::current_dir().unwrap(), Instant::now());
            app.show_tree = false;
            app.diff = Some(Pane::new(false));
            app.diff.as_mut().unwrap().doc = Some(comparison("@@ -1 +1 @@\n-old\n+new\n"));
            let mut frame = |events| {
                ctx.run(
                    RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(960., 700.))),
                        events,
                        ..Default::default()
                    },
                    |ctx| app.render(ctx),
                )
            };
            frame(vec![]);
            let output = frame(vec![]);
            let old = point(&output, "old");
            let new = point(&output, "new");
            assert_eq!(old.y, new.y);
            assert!(old.x < 480. && new.x > 480.);
            {
                let pos = pos2(x, new.y);
                frame(vec![Event::PointerMoved(pos)]);
                for pressed in [true, false] {
                    frame(vec![
                        Event::PointerMoved(pos),
                        Event::PointerButton {
                            pos,
                            button: PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ]);
                }
            }
            assert!(app.chat.draft.as_ref().unwrap().is_diff);
            assert_eq!(app.chat.draft.unwrap().row, raw);
        }
    }

    #[test]
    fn dragging_the_divider_moves_the_right_column() {
        let ctx = Context::default();
        let mut app = initialize(&ctx, std::env::current_dir().unwrap(), Instant::now());
        app.show_tree = false;
        app.diff = Some(Pane::new(false));
        app.diff.as_mut().unwrap().doc = Some(comparison("@@ -1 +1 @@\n-old\n+new\n"));
        let mut frame = |events| {
            ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(960., 700.))),
                    events,
                    ..Default::default()
                },
                |ctx| app.render(ctx),
            )
        };
        frame(vec![]);
        let output = frame(vec![]);

        let y = point(&output, "Before · Index").y;
        let button = |x, pressed| Event::PointerButton {
            pos: pos2(x, y),
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(vec![Event::PointerMoved(pos2(480., y)), button(480., true)]);
        frame(vec![Event::PointerMoved(pos2(580., y))]);
        frame(vec![button(580., false)]);
        let moved = frame(vec![]);
        assert_eq!(point(&output, "old"), point(&moved, "old"));
        assert!((point(&moved, "new").x - point(&output, "new").x - 100.).abs() < 1.);
    }
}
