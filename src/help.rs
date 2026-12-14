use super::*;

const MAC: bool = cfg!(target_os = "macos");

pub fn button(ui: &mut Ui) -> bool {
    let (r, hit) = ui.allocate_exact_size(vec2(30., 27.), Sense::click());
    hit.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, "Help"));
    let color = if hit.hovered() {
        palette().accent
    } else {
        palette().muted
    };
    ui.painter()
        .circle_stroke(r.center(), 8.5, Stroke::new(1.4_f32, color));
    ui.painter().text(
        r.center(),
        Align2::CENTER_CENTER,
        "?",
        FontId::monospace(13.),
        color,
    );
    hit.on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text("Help · Keyboard shortcuts")
        .clicked()
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Language {
    English,
    Japanese,
}

impl Language {
    fn text(self, en: &'static str, ja: &'static str) -> &'static str {
        match self {
            Self::English => en,
            Self::Japanese => ja,
        }
    }
    fn load(path: Option<&Path>) -> Self {
        if path
            .and_then(|p| std::fs::read_to_string(p).ok())
            .is_some_and(|s| s.trim() == "ja")
        {
            Self::Japanese
        } else {
            Self::English
        }
    }
    fn save(self, path: &Path) -> std::io::Result<()> {
        preferences::save(path, self.text("en", "ja"))
    }
}
pub struct Page {
    mac: bool,
    language: Language,
    preference: Option<PathBuf>,
    save_failed: bool,
    terminal_focus: bool,
    focus: Option<Id>,
}

impl Page {
    pub fn open(ctx: &Context, terminal_focus: bool) -> Self {
        let preference = preferences::path("help-language");
        let language = Language::load(preference.as_deref());
        Self {
            language,
            preference,
            save_failed: false,
            mac: MAC,
            terminal_focus,
            focus: ctx.memory(|m| m.focused()),
        }
    }
    pub fn draw(&mut self, ctx: &Context) -> bool {
        let mut close = false;
        let lang = self.language;
        TopBottomPanel::top("help-nav")
            .frame(panel(palette().panel))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    close = tool(ui, lang.text("←  Back", "←  戻る"), false);
                    ui.label(RichText::new(lang.text("Help", "ヘルプ")).color(palette().accent));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        for (choice, label) in [
                            (Language::Japanese, "日本語"),
                            (Language::English, "English"),
                        ] {
                            if tool(ui, label, self.language == choice) && choice != self.language {
                                self.language = choice;
                                self.save_failed = self
                                    .preference
                                    .as_deref()
                                    .is_none_or(|path| choice.save(path).is_err());
                                ctx.request_repaint();
                            }
                        }
                        ui.add_space(8.);
                        ui.separator();
                        ui.add_space(8.);
                        if tool(ui, "Linux", !self.mac) {
                            self.mac = false;
                        }
                        if tool(ui, "macOS", self.mac) {
                            self.mac = true;
                        }
                    });
                });
            });
        let lang = self.language;
        CentralPanel::default()
            .frame(Frame::new().fill(palette().bg))
            .show(ctx, |ui| {
                ScrollArea::vertical()
                    .id_salt("help-scroll")
                    .show(ui, |ui| {
                        let margin = ((ui.available_width() - 1020.) * 0.5).clamp(22., 127.);
                        ui.add_space(22.);
                        Frame::new()
                            .inner_margin(Margin::symmetric(margin as i8, 0))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(
                                        lang.text("Keyboard shortcuts", "キーボードショートカット"),
                                    )
                                    .size(23.)
                                    .color(palette().text),
                                );
                                ui.add_space(8.);
                                ui.colored_label(
                                    palette().muted,
                                    lang.text(
                                        "Open with ? or F1. Press Esc to return to your workspace.",
                                        "右上の「？」または F1 で開き、Esc で元の画面に戻ります。",
                                    ),
                                );
                                ui.add_space(8.);
                                if self.save_failed {
                                    ui.colored_label(
                                        palette().red,
                                        lang.text(
                                            "Could not save the language preference.",
                                            "言語設定を保存できませんでした。",
                                        ),
                                    );
                                }
                                if ui.available_width() > 910. {
                                    ui.spacing_mut().item_spacing.x = 36.;
                                    ui.columns(2, |cols| {
                                        files(&mut cols[0], self.mac, lang);
                                        terminal(&mut cols[1], self.mac, lang);
                                    });
                                } else {
                                    files(ui, self.mac, lang);
                                    terminal(ui, self.mac, lang);
                                }
                                ui.add_space(26.);
                            });
                    });
            });
        close
    }
    pub fn restore(self, ctx: &Context, app: &mut App) {
        app.active = self.terminal_focus && app.term;
        if let Some(id) = self.focus {
            ctx.memory_mut(|m| m.request_focus(id));
        }
        ctx.request_repaint();
    }
}
fn section(ui: &mut Ui, title: &str, items: &[(&str, &str)]) {
    ui.add_space(20.);
    ui.label(RichText::new(title).size(15.).color(palette().accent));
    ui.add_space(6.);
    for &(key, action) in items {
        ui.painter().hline(
            ui.available_rect_before_wrap().x_range(),
            ui.cursor().top(),
            Stroke::new(1_f32, palette().border),
        );
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 38.), Sense::hover());
        let painter = ui.painter();
        painter.text(
            r.left_center(),
            Align2::LEFT_CENTER,
            action,
            FontId::proportional(13.),
            palette().text,
        );
        let keys = painter.layout_no_wrap(key.into(), FontId::monospace(12.), palette().text);
        let cap = Rect::from_center_size(
            r.right_center() - vec2(keys.size().x * 0.5 + 8., 0.),
            vec2(keys.size().x + 16., 23.),
        );
        painter.rect_filled(cap, 4., palette().button);
        painter.galley(cap.center() - keys.size() * 0.5, keys, palette().text);
    }
}
fn files(ui: &mut Ui, mac: bool, lang: Language) {
    section(
        ui,
        lang.text("Files and navigation", "ファイルと表示"),
        &[
            (
                if mac { "⌘ O" } else { "Ctrl + O" },
                lang.text("Open a folder", "フォルダを開く"),
            ),
            (
                if mac { "⌘ P" } else { "Ctrl + P" },
                lang.text("Find a file by path", "パスの一部でファイルを検索"),
            ),
            (
                if mac {
                    "⌘ Shift F"
                } else {
                    "Ctrl + Shift + F"
                },
                lang.text("Search text across files", "ファイルを横断して文字列を検索"),
            ),
            (
                "Enter",
                lang.text("Open the selected match", "選択した検索結果を開く"),
            ),
            (
                if mac { "⌘ B" } else { "Ctrl + B" },
                lang.text("Toggle the file tree", "ファイルツリーの表示切り替え"),
            ),
            (
                if mac { "⌘ R" } else { "Ctrl + R" },
                lang.text("Reload files and changes", "ファイルや差分を再読み込み"),
            ),
            ("F1", lang.text("Toggle Help", "ヘルプの表示切り替え")),
        ],
    );
    section(
        ui,
        lang.text("Editing", "コード編集"),
        &[
            (
                if mac { "⌘ S" } else { "Ctrl + S" },
                lang.text("Save now", "すぐに保存"),
            ),
            (
                if mac { "⌘ Z" } else { "Ctrl + Z" },
                lang.text("Undo", "取り消す"),
            ),
            (
                if mac {
                    "⌘ Shift Z"
                } else {
                    "Ctrl + Shift + Z"
                },
                lang.text("Redo", "やり直す"),
            ),
            (
                if mac { "⌘ A" } else { "Ctrl + A" },
                lang.text("Select all", "すべて選択"),
            ),
            (
                if mac {
                    "⌘ X / C / V"
                } else {
                    "Ctrl + X / C / V"
                },
                lang.text("Cut / Copy / Paste", "切り取り・コピー・貼り付け"),
            ),
        ],
    );
    ui.add_space(9.);
    ui.colored_label(
        palette().muted,
        lang.text(
            "Yomu saves automatically one second after your last edit.",
            "最後の編集から1秒後に自動保存します。",
        ),
    );
}
fn terminal(ui: &mut Ui, mac: bool, lang: Language) {
    section(
        ui,
        lang.text("Inline chat", "インラインチャット"),
        &[
            (
                "Enter",
                lang.text("Send to the selected agent", "選んだエージェントに送信"),
            ),
            ("Esc", lang.text("Close chat", "チャットを閉じる")),
            (
                if mac {
                    "⌘ Shift J"
                } else {
                    "Ctrl + Shift + J"
                },
                lang.text(
                    "Switch focus between chat and terminal",
                    "端末とチャットの間で入力先を切り替え",
                ),
            ),
        ],
    );
    ui.add_space(9.);
    ui.colored_label(
        palette().muted,
        lang.text(
            "Click a line number to ask about that line.",
            "行番号をクリックすると、その行について質問できます。",
        ),
    );
    section(
        ui,
        lang.text("Terminal", "ターミナル"),
        &[
            (
                if mac { "⌘ J / Ctrl + `" } else { "Ctrl + `" },
                lang.text("Toggle the terminal", "ターミナルの表示切り替え"),
            ),
            (
                "Ctrl + C",
                lang.text("Interrupt a running command", "実行中のコマンドを中断"),
            ),
            (
                "Shift + Page Up / Down",
                lang.text("Scroll by one page", "履歴をページ単位で移動"),
            ),
            (
                if mac {
                    "⌘ ↑ / ↓"
                } else {
                    "Shift + Home / End"
                },
                lang.text("Jump to the top or bottom", "履歴の先頭・末尾に移動"),
            ),
            (
                if mac {
                    "Option + ← / →"
                } else {
                    "Alt + ← / →"
                },
                lang.text("Move by one word", "単語単位でカーソルを移動"),
            ),
            (
                if mac {
                    "Option + Delete"
                } else {
                    "Alt + Backspace"
                },
                lang.text("Delete the previous word", "直前の単語を削除"),
            ),
        ],
    );
    ui.add_space(9.);
    ui.colored_label(
        palette().muted,
        if mac {
            lang.text(
                "When the terminal has focus, it receives F1.",
                "端末に入力中は F1 が端末に送られます。",
            )
        } else {
            lang.text(
                "When the terminal has focus, it receives F1 and shortcuts such as Ctrl + P.",
                "端末に入力中は F1 や Ctrl + P などが端末に送られます。",
            )
        },
    );
}

#[test]
fn escape_returns_to_the_same_chat_draft() {
    let ctx = Context::default();
    let mut app = initialize(&ctx, std::env::current_dir().unwrap(), Instant::now());
    app.source = Some(Source::File(app.root.join("file.rb")));
    app.doc = Some(Doc::new("abc".into()));
    app.handle_chat(&ctx, Action::Open(0));
    app.chat.draft.as_mut().unwrap().text = "Question".into();
    let press = |app: &mut App, key| {
        ctx.run(
            RawInput {
                events: vec![Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ctx| app.render(ctx),
        )
    };
    let out = press(&mut app, Key::F1);
    assert!(app.help.is_some());
    assert!(out
        .shapes
        .iter()
        .any(|s| matches!(&s.shape,Shape::Text(t) if matches!(t.galley.text(),"Keyboard shortcuts"|"キーボードショートカット"))));
    let _ = press(&mut app, Key::Escape);
    assert!(app.help.is_none());
    assert_eq!(app.chat.draft.unwrap().text, "Question");
}

#[test]
fn language_switch_persists_independently_of_platform() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Yomu/help-language");
    assert_eq!(Language::load(Some(&path)), Language::English);
    let ctx = Context::default();
    let mut page = Page::open(&ctx, false);
    page.preference = Some(path.clone());
    page.language = Language::English;
    let mut frame = |events| {
        ctx.run(
            RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(960., 720.))),
                ..Default::default()
            },
            |ctx| {
                page.draw(ctx);
            },
        )
    };
    frame(vec![]);
    for (label, expected, title) in [
        ("日本語", Language::Japanese, "キーボードショートカット"),
        ("English", Language::English, "Keyboard shortcuts"),
    ] {
        let out = frame(vec![]);
        let pos = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == label => Some(t.pos + t.galley.size() * 0.5),
                _ => None,
            })
            .unwrap();
        for pressed in [true, false] {
            frame(vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    pressed,
                    button: PointerButton::Primary,
                    modifiers: Modifiers::NONE,
                },
            ]);
        }
        let out = frame(vec![]);
        assert!(out
            .shapes
            .iter()
            .any(|s| matches!(&s.shape,Shape::Text(t) if t.galley.text()==title)));
        assert_eq!(Language::load(Some(&path)), expected);
    }
    assert_eq!(page.mac, MAC);
}
