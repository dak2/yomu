use super::*;
use std::cell::Cell;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Theme {
    #[default]
    Terafox,
    Midnight,
    Plum,
    Carbon,
}

pub struct Palette {
    pub bg: Color32,
    pub panel: Color32,
    pub text: Color32,
    pub accent: Color32,
    pub muted: Color32,
    pub hint: Color32,
    pub surface: Color32,
    pub hover: Color32,
    pub selection: Color32,
    pub input: Color32,
    pub border: Color32,
    pub button: Color32,
    pub blue: Color32,
    pub green: Color32,
    pub amber: Color32,
    pub purple: Color32,
    pub red: Color32,
    pub added: Color32,
    pub removed_bg: Color32,
    pub added_bg: Color32,
}

const fn hex(n: u32) -> Color32 {
    rgb((n >> 16) as u8, (n >> 8) as u8, n as u8)
}

thread_local! {
    static CURRENT: Cell<Theme> = const { Cell::new(Theme::Terafox) };
}
pub fn current() -> Theme {
    CURRENT.get()
}
pub fn palette() -> &'static Palette {
    current().colors()
}

pub fn ansi(index: usize) -> Color32 {
    let p = palette();
    let colors = [
        p.input, p.red, p.green, p.amber, p.blue, p.purple, p.accent, p.text,
    ];
    match index {
        8 => p.muted,
        15 => Color32::WHITE,
        _ => colors[index % 8],
    }
}

impl Theme {
    const ALL: [Self; 4] = [Self::Terafox, Self::Midnight, Self::Plum, Self::Carbon];
    pub fn name(self) -> &'static str {
        match self {
            Self::Terafox => "Terafox",
            Self::Midnight => "Midnight",
            Self::Plum => "Plum",
            Self::Carbon => "Carbon",
        }
    }
    fn colors(self) -> &'static Palette {
        match self {
            Self::Terafox => {
                &const {
                    Palette {
                        bg: hex(0x152528),
                        panel: hex(0x111f22),
                        text: hex(0xdee6e5),
                        accent: hex(0x73d3be),
                        muted: hex(0x91a7aa),
                        hint: hex(0x758395),
                        surface: hex(0x1c3134),
                        hover: hex(0x1f3336),
                        selection: hex(0x244746),
                        input: hex(0x0d1b1e),
                        border: hex(0x34494c),
                        button: hex(0x263f42),
                        blue: hex(0x87beff),
                        green: hex(0x98d9a7),
                        amber: hex(0xeec487),
                        purple: hex(0xcca1fb),
                        red: hex(0xff9da6),
                        added: hex(0x8ee2b3),
                        removed_bg: hex(0x3b212b),
                        added_bg: hex(0x17352d),
                    }
                }
            }
            Self::Midnight => {
                &const {
                    Palette {
                        bg: hex(0x10182b),
                        panel: hex(0x0b1221),
                        text: hex(0xdbe6fd),
                        accent: hex(0x83bcff),
                        muted: hex(0x93a5c7),
                        hint: hex(0x93a5c7),
                        surface: hex(0x192540),
                        hover: hex(0x203151),
                        selection: hex(0x294773),
                        input: hex(0x090f1f),
                        border: hex(0x334463),
                        button: hex(0x243553),
                        blue: hex(0x78d6f5),
                        green: hex(0x9ce2c0),
                        amber: hex(0xffc27e),
                        purple: hex(0xb7a5ff),
                        red: hex(0xff9da8),
                        added: hex(0x86e7bc),
                        removed_bg: hex(0x412438),
                        added_bg: hex(0x153c39),
                    }
                }
            }
            Self::Plum => {
                &const {
                    Palette {
                        bg: hex(0x241c2e),
                        panel: hex(0x1c1626),
                        text: hex(0xf3e6f6),
                        accent: hex(0xf2a6d6),
                        muted: hex(0xb8a4c2),
                        hint: hex(0xb8a4c2),
                        surface: hex(0x33273f),
                        hover: hex(0x41314d),
                        selection: hex(0x583c62),
                        input: hex(0x18121e),
                        border: hex(0x503d59),
                        button: hex(0x45324e),
                        blue: hex(0x96d7ff),
                        green: hex(0xbedf9c),
                        amber: hex(0xffc486),
                        purple: hex(0xd0abff),
                        red: hex(0xff9caa),
                        added: hex(0xa6e9ba),
                        removed_bg: hex(0x51273b),
                        added_bg: hex(0x233d39),
                    }
                }
            }
            Self::Carbon => {
                &const {
                    Palette {
                        bg: hex(0x101010),
                        panel: hex(0x080808),
                        text: hex(0xeaeaea),
                        accent: hex(0xf6c768),
                        muted: hex(0xa3a3a3),
                        hint: hex(0xa3a3a3),
                        surface: hex(0x1e1e1e),
                        hover: hex(0x2a2a2a),
                        selection: hex(0x50432b),
                        input: hex(0x070707),
                        border: hex(0x383838),
                        button: hex(0x303030),
                        blue: hex(0x91cfff),
                        green: hex(0xa3d9a3),
                        amber: hex(0xf6c768),
                        purple: hex(0xdeb0f5),
                        red: hex(0xff9595),
                        added: hex(0x91e6ae),
                        removed_bg: hex(0x452126),
                        added_bg: hex(0x183825),
                    }
                }
            }
        }
    }
    pub fn load(path: Option<&Path>) -> Self {
        path.and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|name| {
                Self::ALL
                    .into_iter()
                    .find(|theme| theme.name() == name.trim())
            })
            .unwrap_or_default()
    }
    pub fn scope(self, draw: impl FnOnce()) {
        let previous = CURRENT.replace(self);
        draw();
        CURRENT.set(previous);
    }
    pub fn apply(self, ctx: &Context) {
        self.scope(|| {
            let mut style = Style::default();
            style.visuals = Visuals::dark();
            style.visuals.panel_fill = palette().bg;
            style.visuals.extreme_bg_color = palette().input;
            style.visuals.window_fill = palette().panel;
            let widgets = &mut style.visuals.widgets;
            widgets.noninteractive.bg_stroke.color = palette().border;
            for (widget, fill, border) in [
                (&mut widgets.inactive, palette().button, palette().border),
                (&mut widgets.hovered, palette().selection, palette().accent),
                (&mut widgets.active, palette().selection, palette().accent),
                (&mut widgets.open, palette().selection, palette().accent),
            ] {
                widget.weak_bg_fill = fill;
                widget.bg_fill = fill;
                widget.bg_stroke.color = border;
            }
            style.visuals.override_text_color = Some(palette().text);
            style.visuals.selection.bg_fill = palette().selection;
            style.spacing.button_padding = vec2(10., 6.);
            style.spacing.item_spacing = vec2(6., 0.);
            ctx.set_style(style);
        });
    }
    pub fn menu(&mut self, ui: &mut Ui) {
        ui.menu_button(
            RichText::new(format!("●  {}", self.name())).color(palette().accent),
            |ui| {
                ui.set_min_width(168.);
                for choice in Self::ALL {
                    let (r, response) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 30.), Sense::click());
                    let p = ui.painter();
                    if response.hovered() || *self == choice {
                        p.rect_filled(
                            r,
                            4.,
                            if response.hovered() {
                                palette().selection
                            } else {
                                palette().hover
                            },
                        );
                    }
                    let c = choice.colors();
                    let sample =
                        Rect::from_center_size(r.left_center() + vec2(28., 0.), vec2(44., 20.));
                    p.rect(
                        sample,
                        4.,
                        c.bg,
                        Stroke::new(1_f32, palette().border),
                        StrokeKind::Inside,
                    );
                    for (i, color) in [c.accent, c.purple, c.green].into_iter().enumerate() {
                        p.circle_filled(
                            sample.center() + vec2((i as f32 - 1.) * 11., 0.),
                            3.7,
                            color,
                        );
                    }
                    p.text(
                        r.left_center() + vec2(60., 0.),
                        Align2::LEFT_CENTER,
                        choice.name(),
                        FontId::proportional(14.),
                        palette().text,
                    );
                    if *self == choice {
                        p.circle_filled(r.right_center() - vec2(12., 0.), 3., palette().accent);
                    }
                    if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        *self = choice;
                        ui.close_menu();
                    }
                }
            },
        )
        .response
        .on_hover_text("Color theme");
    }
}

#[test]
fn themes_round_trip_and_invalid_preferences_use_terafox() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("theme");
    for choice in Theme::ALL {
        preferences::save(&path, choice.name()).unwrap();
        assert_eq!(Theme::load(Some(&path)), choice);
    }
    for old in ["Paper", "Dawn", "unknown"] {
        preferences::save(&path, old).unwrap();
        assert_eq!(Theme::load(Some(&path)), Theme::Terafox);
    }
}

#[test]
fn toolbar_menu_selects_midnight() {
    let ctx = Context::default();
    let mut choice = Theme::default();
    choice.apply(&ctx);
    let mut frame = |events| {
        ctx.run(
            RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(640., 400.))),
                ..Default::default()
            },
            |ctx| {
                TopBottomPanel::top("tools").show(ctx, |ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| choice.menu(ui));
                });
            },
        )
    };
    for text in ["●  Terafox", "Midnight"] {
        frame(vec![]);
        let output = frame(vec![]);
        let pos = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == text => Some(t.pos + t.galley.size() * 0.5),
                _ => None,
            })
            .expect(text);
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
    assert_eq!(choice, Theme::Midnight);
}
