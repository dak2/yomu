use super::*;
use std::collections::VecDeque;

#[derive(Default)]
pub struct Threads(VecDeque<Turn>);
struct Turn {
    location: String,
    session: Session,
    question: String,
    answer: String,
    watching: bool,
    started: Instant,
}

fn compact(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}
fn prompt_marker(s: &str) -> bool {
    s.trim_start().starts_with(['›', '❯', '»']) || s.trim_start().starts_with("> ")
}
fn separator(s: &str) -> bool {
    s.chars()
        .take(4)
        .filter(|c| matches!(c, '─' | '━' | '╌' | '═'))
        .count()
        == 4
}
fn reply(screen: &str, location: &str, question: &str) -> Option<String> {
    let lines: Vec<_> = screen.lines().collect();
    let tag = compact(&format!("[{location}]"));
    let needle = compact(question);
    let mut end = None;
    for i in (0..lines.len()).rev() {
        let first = lines[i].trim_start_matches(|c: char| {
            c.is_whitespace() || matches!(c, '›' | '❯' | '»' | '>' | '│' | '┃' | '╭' | '┌')
        });
        if !first.starts_with('[') {
            continue;
        }
        let mut block = String::new();
        for (j, l) in lines[i..].iter().take(80).enumerate() {
            if j > 0 && prompt_marker(l) {
                break;
            }
            block
                .push_str(&compact((if j == 0 { first } else { l }).trim_matches(
                    |c: char| c.is_whitespace() || matches!(c, '│' | '┃'),
                )));
            if !block.starts_with(&tag) && !tag.starts_with(&block) && !block.contains(&tag) {
                break;
            }
            if block.contains(&tag) && block.ends_with(&needle) {
                end = Some(i + j + 1);
                break;
            }
        }
        if end.is_some() {
            break;
        }
    }
    let mut out = Vec::new();
    for raw in &lines[end?..] {
        let line = raw.trim_end();
        let t = line.trim_start();
        if (t.starts_with('[') && t.contains("] ") && t.contains(':'))
            || prompt_marker(t)
            || t.starts_with("Ask Codex")
            || t.contains(" for shortcuts")
            || t.starts_with("╰─") && !out.is_empty()
        {
            break;
        }
        if separator(t)
            || t.starts_with("╰─")
            || t.starts_with("✻ ")
            || t.starts_with("✽ ")
            || t.starts_with("• Working")
            || t.starts_with("Thinking…")
            || t.starts_with("Esc to interrupt")
            || t.contains("esc to interrupt")
        {
            continue;
        }
        if out.is_empty() && t.is_empty() {
            continue;
        }
        let content = t
            .strip_prefix("• ")
            .or_else(|| t.strip_prefix("⏺ "))
            .unwrap_or_else(|| line.strip_prefix("  ").unwrap_or(line));
        out.push(content);
    }
    let answer = out.join("\n");
    let answer = answer.trim();
    (!answer.is_empty()).then(|| answer.chars().take(32000).collect())
}
impl Threads {
    pub fn clear(&mut self) {
        self.0.clear()
    }
    pub fn record(&mut self, location: &str, session: Session, question: String) {
        for turn in self
            .0
            .iter_mut()
            .rev()
            .filter(|t| t.session == session && t.watching)
            .skip(3)
        {
            turn.watching = false
        }
        if self.0.len() >= 128 {
            self.0.pop_front();
        }
        self.0.push_back(Turn {
            location: location.into(),
            session,
            question,
            answer: String::new(),
            watching: true,
            started: Instant::now(),
        })
    }
    pub fn update(&mut self, ctx: &Context, sessions: &mut [Option<terminal::Shell>]) {
        for session in Session::AGENTS {
            let Some(shell) = sessions[session as usize].as_mut() else {
                continue;
            };
            let mut turns = self
                .0
                .iter_mut()
                .rev()
                .filter(|t| t.watching && t.session == session)
                .peekable();
            if turns.peek().is_none() {
                continue;
            }
            let Some(screen) = shell.transcript(ctx) else {
                continue;
            };
            let mut newer_visible = false;
            for turn in turns {
                if let Some(answer) = reply(&screen, &turn.location, &turn.question) {
                    turn.answer = answer;
                    turn.watching = !newer_visible && !shell.ended;
                    newer_visible = true;
                } else if shell.ended || newer_visible {
                    turn.watching = false;
                }
            }
        }
    }
    pub fn count(&self, location: &str) -> usize {
        self.0.iter().filter(|t| t.location == location).count()
    }
    pub fn show(&self, ui: &mut Ui, location: &str, height: f32, font: &FontId) {
        let width = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        let mut view = ui.new_child(
            UiBuilder::new()
                .max_rect(rect)
                .layout(Layout::top_down(Align::Min)),
        );
        view.set_clip_rect(ui.clip_rect().intersect(rect));
        ScrollArea::vertical()
            .id_salt(("thread", location))
            .max_height(height)
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(&mut view, |ui| {
                ui.set_width(ui.available_width());
                for turn in self.0.iter().filter(|t| t.location == location) {
                    message(ui, "You", &turn.question, palette().accent, font);
                    let answer = if !turn.answer.is_empty() {
                        turn.answer.as_str()
                    } else if turn.watching && turn.started.elapsed().as_secs() < 8 {
                        ui.ctx().request_repaint_after(
                            std::time::Duration::from_secs(8)
                                .saturating_sub(turn.started.elapsed()),
                        );
                        "Waiting for reply…"
                    } else {
                        "Check the terminal for output or an approval request."
                    };
                    message(ui, turn.session.label(), answer, palette().purple, font);
                }
            });
    }
}
fn message(ui: &mut Ui, name: &str, body: &str, tint: Color32, font: &FontId) {
    ui.add_space(5.);
    ui.horizontal_top(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(23., 23.), Sense::hover());
        ui.painter().rect_filled(r, 6., tint.gamma_multiply(0.18));
        ui.painter().text(
            r.center(),
            Align2::CENTER_CENTER,
            &name[..1],
            FontId::proportional(14.),
            tint,
        );
        ui.vertical(|ui| {
            ui.label(RichText::new(name).strong().size(12.).color(tint));
            ui.add_space(2.);
            ui.add(
                Label::new(
                    RichText::new(body)
                        .font(FontId::new(14., font.family.clone()))
                        .color(palette().text),
                )
                .wrap()
                .selectable(true),
            );
        });
    });
    ui.add_space(5.);
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn codex_reply_excludes_composer_and_status() {
        let screen="› [internal/ci/github.go:140] URL string\n   What does html_url store?\n\n• The JSON field html_url maps to the URL field in Go.\n\n  Next paragraph.\n────────────\n› Ask Codex to do anything\n────────────\nGPT-6.3";
        assert_eq!(
            reply(
                screen,
                "internal/ci/github.go:140",
                "What does html_url store?"
            )
            .unwrap(),
            "The JSON field html_url maps to the URL field in Go.\n\nNext paragraph."
        );
        assert!(reply(screen, "other:1", "What does html_url store?").is_none());
    }
    #[test]
    fn separate_turns_on_one_line() {
        let screen =
            "❯ [lib/a.rb:2] def x\n  why?\n⏺ first\n❯ [lib/a.rb:2] def x\n  explain\n⏺ second\n❯ ";
        assert_eq!(
            reply(screen, "lib/a.rb:2", "why?").as_deref(),
            Some("first")
        );
        assert_eq!(
            reply(screen, "lib/a.rb:2", "explain").as_deref(),
            Some("second")
        );
        assert!(reply(screen, "lib/a.rb:2", "absent").is_none());
    }
    #[test]
    fn pty_response_reaches_thread() {
        let ctx = Context::default();
        let mut sessions: [Option<terminal::Shell>; 6] = Default::default();
        sessions[1] = Some(terminal::Shell::simulated(
            ctx.clone(),
            r#"printf '\033[48;2;77;77;77m› [lib/a.rb:2] def x\033[0m\n  Explain this\n\n• This is a test.\n› Ask Codex' "#,
        ));
        let mut threads = Threads::default();
        threads.record("lib/a.rb:2", Session::Codex, "Explain this".into());
        for _ in 0..100 {
            threads.update(&ctx, &mut sessions);
            if !threads.0[0].answer.is_empty() {
                break;
            }
            thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(threads.0[0].answer, "This is a test.");
    }
}
