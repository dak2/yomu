use super::*;
use std::io::Read;

#[derive(PartialEq, Clone, Debug)]
pub enum Source {
    File(PathBuf),
    Diff(bool),
}
pub struct Doc {
    pub jump: Option<search::Location>,
    highlight: Option<usize>,
    pub comparison: Option<split::Index>,
    pub text: String,
    pub lines: Vec<usize>,
    pub buffer: Option<editor::Buffer>,
}
impl Doc {
    pub fn new(text: String) -> Self {
        let mut lines = vec![0];
        lines.extend(text.match_indices('\n').map(|(i, _)| i + 1));
        Self {
            text,
            lines,
            buffer: None,
            jump: None,
            highlight: None,
            comparison: None,
        }
    }
    pub fn dirty(&self) -> bool {
        self.buffer.as_ref().is_some_and(|b| b.dirty)
    }
    pub fn line(&self, i: usize) -> &str {
        self.text[self.lines[i]..self.lines.get(i + 1).copied().unwrap_or(self.text.len())]
            .trim_end_matches(['\r', '\n'])
    }
    pub fn read(root: &Path, source: &Source) -> std::io::Result<Self> {
        const MAX: u64 = 16 * 1024 * 1024;
        let mut bytes = Vec::new();
        match source {
            Source::File(path) => {
                if !path.is_file() {
                    return Err(std::io::Error::other("Not a regular file"));
                }
                std::fs::File::open(path)?
                    .take(MAX + 1)
                    .read_to_end(&mut bytes)?;
                if bytes.contains(&0) {
                    return Ok(Self::new("Binary file".into()));
                }
            }
            Source::Diff(staged) => {
                use std::process::{Command, Stdio};
                let mut cmd = Command::new("git");
                cmd.current_dir(root).args([
                    "-c",
                    "diff.suppressBlankEmpty=false",
                    "--no-pager",
                    "diff",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--no-color",
                    "--src-prefix=a/",
                    "--dst-prefix=b/",
                    "--output-indicator-new=+",
                    "--output-indicator-old=-",
                    "--output-indicator-context= ",
                ]);
                if *staged {
                    cmd.arg("--cached");
                }
                let mut child = cmd
                    .args(["--", "."])
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn()?;
                child
                    .stdout
                    .take()
                    .unwrap()
                    .take(MAX + 1)
                    .read_to_end(&mut bytes)?;
                if bytes.len() as u64 > MAX {
                    let _ = child.kill();
                }
                let status = child.wait()?;
                if bytes.is_empty() {
                    return Ok(Self::new(
                        if status.success() {
                            "No changes to tracked files"
                        } else {
                            "Cannot read Git diff. Open a Git working directory."
                        }
                        .into(),
                    ));
                }
            }
        }
        if let Source::File(path) = source {
            if bytes.len() as u64 <= MAX && std::str::from_utf8(&bytes).is_ok() {
                let mut text = String::from_utf8(bytes).unwrap();
                let buffer = editor::Buffer::open(path, &mut text);
                let mut doc = Self::new(text);
                doc.buffer = buffer;
                return Ok(doc);
            }
        }
        if bytes.len() as u64 > MAX {
            bytes.truncate(MAX as usize);
            bytes.extend_from_slice(b"\n[Preview limited to 16 MiB]")
        }
        let mut doc = Self::new(
            String::from_utf8(bytes)
                .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()),
        );
        if matches!(source, Source::Diff(_)) {
            doc.comparison = Some(split::Index::parse(&doc));
        }
        Ok(doc)
    }
}
pub fn layout(s: &str, hash: bool) -> text::LayoutJob {
    let mut job = text::LayoutJob::default();
    let mut append = |word: &str, color| {
        job.append(
            word,
            0.,
            TextFormat {
                font_id: crate::code_font(),
                color,
                ..Default::default()
            },
        )
    };
    let blue = palette().blue;
    let green = palette().green;
    let amber = palette().amber;
    let mut rest = s;
    while !rest.is_empty() {
        let mut it = rest.char_indices();
        let c = it.next().unwrap().1;
        if rest.starts_with("//") || hash && c == '#' {
            append(rest, palette().muted);
            break;
        }
        let mut end = c.len_utf8();
        let mut fg = palette().text;
        if c == '"' || c == '\'' || c == '`' {
            let mut escape = false;
            for (i, ch) in it {
                end = i + ch.len_utf8();
                if !escape && ch == c {
                    break;
                }
                escape = !escape && ch == '\\';
            }
            fg = green;
        } else if c.is_alphanumeric() || c == '_' {
            for (i, ch) in it {
                if !(ch.is_alphanumeric() || ch == '_') {
                    break;
                }
                end = i + ch.len_utf8()
            }
            fg = match &rest[..end] {
                "def" | "class" | "module" | "end" | "do" | "fn" | "struct" | "enum" | "pub"
                | "impl" | "let" | "mut" | "use" | "mod" | "return" | "if" | "else" | "elsif"
                | "for" | "while" | "match" | "in" | "as" | "from" | "import" | "export"
                | "const" | "var" | "function" | "async" | "await" | "true" | "false" | "nil"
                | "self" | "type" | "interface" | "new" | "private" | "unless" => palette().purple,
                _ if c.is_numeric() => amber,
                _ if c.is_uppercase() || rest[end..].starts_with('(') => blue,
                _ => palette().text,
            };
        } else if c == ' ' {
            end = rest.len() - rest.trim_start_matches(' ').len()
        }
        append(&rest[..end], fg);
        rest = &rest[end..];
    }
    job
}
pub fn draw(
    ui: &mut Ui,
    doc: &mut Doc,
    source: &Source,
    id: u64,
    chat: &mut Chat,
    view: &mut split::View,
) -> Action {
    let mut action = Action::None;
    let raw_anchor = chat
        .draft
        .as_ref()
        .filter(|d| d.is_diff == matches!(source, Source::Diff(_)))
        .map(|d| d.row);
    let split = doc.comparison.as_ref();
    if let (Some(_), Source::Diff(staged)) = (split, source) {
        view.header(ui, *staged);
    }
    let count = split.map_or(doc.lines.len(), split::Index::len);
    let anchor = match split {
        Some(index) => raw_anchor.and_then(|r| index.position(r)),
        None => raw_anchor,
    };
    let viewport = ui.available_rect_before_wrap();
    let extra = chat
        .draft
        .as_ref()
        .filter(|_| anchor.is_some())
        .map_or(0, |d| d.rows(ui.available_height()));
    let left = ui.available_rect_before_wrap().left();

    let hash = matches!(source,Source::File(p) if matches!(p.extension().and_then(|s|s.to_str()),Some("rb"|"py"|"sh"|"toml"|"yaml"|"yml")));
    if doc.buffer.is_some() {
        return editor::draw(ui, doc, id, chat, hash);
    }
    let width = ui.available_width();
    let id = (id, split.is_some());
    let mut scroll = ScrollArea::both().id_salt(id).auto_shrink([false, false]);
    if let Some(row) = anchor.filter(|_| chat.draft.as_ref().is_some_and(|d| d.focus)) {
        let key = ui.make_persistent_id(Id::new(id));
        let old = scroll_area::State::load(ui.ctx(), key)
            .unwrap_or_default()
            .offset
            .y;
        let top = row as f32 * 21.;
        let bottom = top + ((extra + 1) as f32 * 21.) + 6.;
        let offset = old.min(top).max(bottom - ui.available_height()).max(0.);
        scroll = scroll.vertical_scroll_offset(offset);
    }
    if let Some(jump) = doc.jump.take() {
        doc.highlight = Some(jump.row);
        let row = jump.row
            + if anchor.is_some_and(|a| a < jump.row) {
                extra
            } else {
                0
            };
        scroll = scroll.scroll_offset(vec2(
            0.,
            (row as f32 * 21. - viewport.height() * 0.35).max(0.),
        ));
    }
    scroll.show_rows(ui, 21., count + extra, |ui, range| {
        let mut row = range.start;
        while row < range.end {
            let mut i = row;
            if let Some(a) = anchor {
                if row > a && row <= a + extra {
                    let offset = row - a - 1;
                    let y = ui.cursor().top() - offset as f32 * 21.;
                    let indent = if width > 470. { 64. } else { 6. };
                    let rect = Rect::from_min_size(
                        pos2(left + indent, y + 3.),
                        vec2((width - indent - 10.).min(760.), extra as f32 * 21. - 6.),
                    );
                    let event = chat.draw(ui, rect);
                    if event != Action::None {
                        action = event
                    }
                    ui.add_space((extra - offset) as f32 * 21.);
                    row = a + extra + 1;
                    continue;
                }
                if row > a + extra {
                    i -= extra
                }
            }
            row += 1;
            if split.is_some() {
                let event = view.row(ui, doc, i, viewport, raw_anchor);
                if event != Action::None {
                    action = event
                }
                continue;
            }
            let line = doc.line(i);
            let end = line.char_indices().nth(4096).map_or(line.len(), |(n, _)| n);
            let mut s = line[..end].replace('\t', "    ");
            if end < line.len() {
                s.push('…')
            }
            let job = layout(&s, hash);
            let galley = ui.fonts(|f| f.layout_job(job));
            let (r, response) =
                ui.allocate_exact_size(vec2(width.max(galley.size().x + 86.), 21.), Sense::click());
            let p = ui.painter();
            if doc.highlight == Some(i) {
                p.rect_filled(r, 0., palette().selection);
            } else if anchor == Some(i) {
                p.rect_filled(r, 0., palette().surface);
            } else if response.hovered() {
                p.rect_filled(r, 0., palette().panel);
            }
            p.text(
                r.left_center() + vec2(50., 0.),
                Align2::RIGHT_CENTER,
                i + 1,
                FontId::monospace(12.),
                palette().muted,
            );
            p.galley(r.min + vec2(70., 2.), galley, palette().text);
            if response.double_clicked()
                || response.clicked()
                    && response
                        .interact_pointer_pos()
                        .is_some_and(|p| p.x < left + 64.)
            {
                action = Action::Open(i);

                ui.ctx().request_repaint();
            }
            response.context_menu(|ui| {
                if ui.button("Copy line").clicked() {
                    ui.ctx().copy_text(line.to_owned());
                    ui.close_menu();
                }
            });
        }
    });
    action
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn utf8_and_crlf() {
        let doc = Doc::new("あ\r\nb\n".into());
        assert_eq!([doc.line(0), doc.line(1), doc.line(2)], ["あ", "b", ""])
    }
}
#[test]
fn staged_and_working_tree_are_separate() {
    let dir = std::env::temp_dir().join(format!("yomu-test-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let git = |args: &[&str]| {
        assert!(std::process::Command::new("git")
            .current_dir(&dir)
            .args(args)
            .status()
            .unwrap()
            .success())
    };
    git(&["init", "-q"]);
    std::fs::write(dir.join("test.rb"), "first\n").unwrap();
    git(&["add", "test.rb"]);
    std::fs::write(dir.join("test.rb"), "second\n").unwrap();
    let staged = Doc::read(&dir, &Source::Diff(true)).unwrap().text;
    let working = Doc::read(&dir, &Source::Diff(false)).unwrap().text;
    std::fs::remove_dir_all(dir).unwrap();
    assert!(staged.contains("+first") && !staged.contains("+second"));
    assert!(working.contains("-first") && working.contains("+second"));
}
