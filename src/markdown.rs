//! Message text as Mattermost shows it: Markdown with single line breaks kept, bare links and
//! @mentions highlighted. Covers the common subset (bold, italic, strike, code, links, headings,
//! lists, quotes, code blocks, tables as plain rows).
use eframe::egui::{self, Color32, FontFamily, RichText};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

#[derive(Default, Clone, Copy, PartialEq, Debug)]
struct Style {
    strong: bool,
    em: bool,
    strike: bool,
    heading: Option<f32>,
}

/// Adds text to the paragraph. The reader hands text over in pieces (around an escaped `\_`, say);
/// pieces that look alike are joined, so a link stays one link instead of several side by side.
fn push_text(spans: &mut Vec<(String, Style, Option<String>)>, text: &str, style: Style, link: &Option<String>) {
    match spans.last_mut() {
        Some((t, s, l)) if *s == style && l == link => t.push_str(text),
        _ => spans.push((text.to_string(), style, link.clone())),
    }
}

enum Block {
    Para(Vec<(String, Style, Option<String>)>),
    /// (language from the fence, code)
    Code(String, String),
}

/// Draws the message. Returns the @username clicked, or "" when the text itself was clicked
/// (a click, not a drag that selects text).
/// `emoji` draws a `:name:` code as a picture and says whether it could.
/// `me` is the signed-in username: mentions of it are highlighted.
pub fn show(ui: &mut egui::Ui, text: &str, link: Color32, me: &str, emoji: &mut dyn FnMut(&mut egui::Ui, &str) -> bool) -> Option<String> {
    let mut clicked = None;
    let mut style = Style::default();
    let mut link_to: Option<String> = None;
    let mut spans: Vec<(String, Style, Option<String>)> = vec![];
    let mut blocks: Vec<(usize, bool, Block)> = vec![]; // (indent, quote, block)
    let mut lists: Vec<Option<u64>> = vec![];
    let mut quote = 0usize;
    let mut code: Option<String> = None;
    let mut lang = String::new();
    let flush = |spans: &mut Vec<_>, blocks: &mut Vec<_>, lists: &Vec<Option<u64>>, quote| {
        if !spans.is_empty() {
            blocks.push((lists.len(), quote > 0, Block::Para(std::mem::take(spans))));
        }
    };
    for ev in Parser::new_ext(text, Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES) {
        match ev {
            Event::Start(Tag::Strong) => style.strong = true,
            Event::End(TagEnd::Strong) => style.strong = false,
            Event::Start(Tag::Emphasis) => style.em = true,
            Event::End(TagEnd::Emphasis) => style.em = false,
            Event::Start(Tag::Strikethrough) => style.strike = true,
            Event::End(TagEnd::Strikethrough) => style.strike = false,
            Event::Start(Tag::Heading { level, .. }) => {
                flush(&mut spans, &mut blocks, &lists, quote);
                style.heading = Some(22.0 - 2.0 * level as usize as f32);
            }
            Event::End(TagEnd::Heading(_)) => {
                flush(&mut spans, &mut blocks, &lists, quote);
                style.heading = None;
            }
            Event::Start(Tag::Link { dest_url, .. }) => link_to = Some(dest_url.to_string()),
            Event::End(TagEnd::Link) => link_to = None,
            Event::Start(Tag::BlockQuote(_)) => quote += 1,
            Event::End(TagEnd::BlockQuote(_)) => {
                flush(&mut spans, &mut blocks, &lists, quote);
                quote -= 1;
            }
            Event::Start(Tag::List(start)) => {
                flush(&mut spans, &mut blocks, &lists, quote);
                lists.push(start);
            }
            Event::End(TagEnd::List(_)) => {
                flush(&mut spans, &mut blocks, &lists, quote);
                lists.pop();
            }
            Event::Start(Tag::Item) => {
                flush(&mut spans, &mut blocks, &lists, quote);
                let marker = match lists.last_mut() {
                    Some(Some(n)) => {
                        *n += 1;
                        format!("{}. ", *n - 1)
                    }
                    _ => "•  ".into(),
                };
                spans.push((marker, Style::default(), None));
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                flush(&mut spans, &mut blocks, &lists, quote);
                lang = match kind {
                    pulldown_cmark::CodeBlockKind::Fenced(info) => info.split_whitespace().next().unwrap_or("").to_lowercase(),
                    _ => String::new(),
                };
                code = Some(String::new());
            }
            Event::End(TagEnd::CodeBlock) => {
                if let Some(c) = code.take() {
                    blocks.push((lists.len(), quote > 0, Block::Code(std::mem::take(&mut lang), c.trim_end().to_string())));
                }
            }
            Event::Text(t) => match &mut code {
                Some(c) => c.push_str(&t),
                None => push_text(&mut spans, &t, style, &link_to),
            },
            Event::Code(t) => spans.push((t.to_string(), Style { heading: Some(0.0), ..style }, None)),
            // Mattermost keeps single line breaks
            Event::SoftBreak | Event::HardBreak => spans.push(("\n".into(), style, None)),
            Event::End(TagEnd::Paragraph) | Event::End(TagEnd::TableRow) | Event::End(TagEnd::TableHead) => {
                flush(&mut spans, &mut blocks, &lists, quote)
            }
            Event::End(TagEnd::TableCell) => spans.push(("   ".into(), style, None)),
            Event::Rule => blocks.push((0, false, Block::Para(vec![("―――――".into(), Style::default(), None)]))),
            Event::Html(t) | Event::InlineHtml(t) => spans.push((t.to_string(), style, None)),
            _ => {}
        }
    }
    flush(&mut spans, &mut blocks, &lists, quote);

    let spacing = ui.spacing().item_spacing;
    ui.spacing_mut().item_spacing.y = 4.0;
    for (indent, quoted, block) in blocks {
        ui.horizontal_top(|ui| {
            ui.add_space(indent.saturating_sub(1) as f32 * 18.0);
            if quoted {
                let (r, _) = ui.allocate_exact_size(egui::vec2(3.0, 18.0), egui::Sense::hover());
                ui.painter().rect_filled(r, 1, ui.visuals().weak_text_color());
            }
            ui.vertical(|ui| match block {
                Block::Code(lang, c) => {
                    egui::Frame::new()
                        .fill(ui.visuals().faint_bg_color)
                        .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
                        .corner_radius(4)
                        .inner_margin(8)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let theme = egui_extras::syntax_highlighting::CodeTheme::from_style(ui.style());
                            // syntect knows languages by name or file extension; unknown ones stay plain
                            let mut job = egui_extras::syntax_highlighting::highlight(ui.ctx(), ui.style(), &theme, &c, alias(&lang));
                            job.wrap.max_width = ui.available_width();
                            if ui.add(egui::Label::new(job).selectable(true)).clicked() {
                                clicked = Some(String::new());
                            }
                        });
                }
                Block::Para(spans) => {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        for (t, st, href) in spans {
                            if let Some(m) = span(ui, &t, st, href, quoted, link, me, &mut *emoji) {
                                clicked = Some(m);
                            }
                        }
                    });
                }
            });
        });
    }
    ui.spacing_mut().item_spacing = spacing;
    clicked
}

fn rich(t: &str, st: Style, quoted: bool) -> RichText {
    let mut r = RichText::new(t);
    match st.heading {
        Some(0.0) => r = r.code(),
        Some(size) => r = r.size(size).family(bold()),
        None => {}
    }
    if st.strong {
        r = r.family(bold());
    }
    if st.em {
        r = r.italics();
    }
    if st.strike {
        r = r.strikethrough();
    }
    if quoted {
        r = r.weak();
    }
    r
}

#[allow(clippy::too_many_arguments)]
fn span(ui: &mut egui::Ui, t: &str, st: Style, href: Option<String>, quoted: bool, link: Color32, me: &str, emoji: &mut dyn FnMut(&mut egui::Ui, &str) -> bool) -> Option<String> {
    let mut clicked = None;
    if let Some(h) = href {
        link_menu(ui.hyperlink_to(rich(t, st, quoted).color(link), &h), &h);
        return None;
    }
    if st.heading == Some(0.0) {
        ui.add(egui::Label::new(rich(t, st, quoted)).wrap());
        return None;
    }
    // bare links and @mentions inside plain text
    let mut plain = String::new();
    let mut text_clicked = false;
    let flush = |ui: &mut egui::Ui, plain: &mut String| -> bool {
        if plain.is_empty() {
            return false;
        }
        let hit = ui.add(egui::Label::new(rich(plain, st, quoted)).wrap().selectable(true)).clicked();
        plain.clear();
        hit
    };
    for word in t.split_inclusive(|c: char| c.is_whitespace()) {
        let w = word.trim_end();
        let tail = &word[w.len()..];
        let w_clean = w.trim_end_matches(['.', ',', ')', '!', '?', ':', ';']);
        let w_emoji = w.trim_end_matches(['.', ',', ')', '!', '?', ';']);
        if let Some(name) = crate::emoji::code_name(w_emoji) {
            text_clicked |= flush(ui, &mut plain);
            if !emoji(ui, name) {
                plain.push_str(w_emoji);
            }
            plain.push_str(&w[w_emoji.len()..]);
            plain.push_str(tail);
        } else if w_clean.starts_with("http://") || w_clean.starts_with("https://") {
            text_clicked |= flush(ui, &mut plain);
            link_menu(ui.hyperlink_to(rich(w_clean, st, quoted).color(link), w_clean), w_clean);
            plain.push_str(&w[w_clean.len()..]);
            plain.push_str(tail);
        } else if w_clean.len() > 1 && w_clean.starts_with('@') {
            text_clicked |= flush(ui, &mut plain);
            let name = w_clean.trim_start_matches('@');
            let t = crate::theme::th();
            if is_special_mention(name) {
                // @all, @channel, @here notify everyone: highlighted, not a person to open
                ui.label(rich(w_clean, st, quoted).background_color(t.mention_highlight_bg).color(t.mention_highlight_link));
            } else {
                let mut text = rich(w_clean, st, quoted).family(bold()).color(link);
                if name.eq_ignore_ascii_case(me) {
                    text = text.background_color(t.mention_highlight_bg).color(t.mention_highlight_link);
                }
                let r = ui.add(egui::Label::new(text).sense(egui::Sense::click()));
                if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    clicked = Some(name.to_string());
                }
            }
            plain.push_str(&w[w_clean.len()..]);
            plain.push_str(tail);
        } else {
            plain.push_str(word);
        }
    }
    text_clicked |= flush(ui, &mut plain);
    clicked.or(text_clicked.then(String::new))
}

/// Loads a proper UI font (Open Sans, what Mattermost uses, else the system sans-serif) with a
/// real bold face, plus the system monospace font. egui's own fonts stay as fallbacks (emoji).
pub fn install_fonts(ctx: &egui::Context) {
    // (file, face index in a .ttc collection)
    let home = dirs::home_dir().unwrap_or_default();
    let in_home = |rel: &str| home.join(rel).to_string_lossy().into_owned();
    let first = |paths: &[(String, u32)]| paths.iter().find_map(|(p, i)| std::fs::read(p).ok().map(|d| (d, *i)));
    let fc = |pat: &str| -> Option<(Vec<u8>, u32)> {
        // fontconfig: Linux and BSD; macOS falls back to its system fonts below
        let out = std::process::Command::new("fc-match").args(["-f", "%{file}", pat]).output().ok()?;
        std::fs::read(String::from_utf8(out.stdout).ok()?).ok().map(|d| (d, 0))
    };
    let p = |s: &str, i: u32| (s.to_string(), i);
    let open_sans = |face: &str| -> Vec<(String, u32)> {
        vec![
            (format!("/usr/share/fonts/TTF/OpenSans-{face}.ttf"), 0),
            (format!("/usr/share/fonts/open-sans/OpenSans-{face}.ttf"), 0),
            (format!("/usr/share/fonts/truetype/open-sans/OpenSans-{face}.ttf"), 0),
            (in_home(&format!("Library/Fonts/OpenSans-{face}.ttf")), 0),
            (format!("/Library/Fonts/OpenSans-{face}.ttf"), 0),
        ]
    };
    // Windows: Segoe UI, Segoe UI Semibold, Consolas and the colour Segoe UI Emoji
    let win = |f: &str| (format!("{}\\Fonts\\{f}", std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into())), 0);
    let regular = first(&open_sans("Regular"))
        .or_else(|| fc("sans-serif"))
        .or_else(|| first(&[win("segoeui.ttf")]))
        // macOS: Helvetica Neue, face 0 = Regular
        .or_else(|| first(&[p("/System/Library/Fonts/HelveticaNeue.ttc", 0)]));
    let bold_face = first(&open_sans("SemiBold"))
        .or_else(|| first(&open_sans("Bold")))
        .or_else(|| fc("sans-serif:bold"))
        .or_else(|| first(&[win("seguisb.ttf"), win("segoeuib.ttf")]))
        // macOS: Helvetica Neue, face 1 = Bold
        .or_else(|| first(&[p("/System/Library/Fonts/HelveticaNeue.ttc", 1)]));
    let mono = fc("monospace").or_else(|| first(&[win("consola.ttf"), p("/System/Library/Fonts/Menlo.ttc", 0), p("/System/Library/Fonts/SFNSMono.ttf", 0)]));
    // colour emoji: egui draws COLR/CBDT/sbix glyphs, so a colour font placed before its one-colour emoji font wins
    let emoji = first(&[
        p("/usr/share/fonts/noto/NotoColorEmoji.ttf", 0),
        p("/usr/share/fonts/truetype/noto/NotoColorEmoji.ttf", 0),
        p("/usr/share/fonts/google-noto-emoji/NotoColorEmoji.ttf", 0),
        p("/usr/share/fonts/TTF/Twemoji.ttf", 0),
        p("/System/Library/Fonts/Apple Color Emoji.ttc", 0),
        win("seguiemj.ttf"),
    ])
    .or_else(|| {
        let out = std::process::Command::new("fc-match").args(["-f", "%{file}", "emoji:color=true"]).output().ok()?;
        let path = String::from_utf8(out.stdout).ok()?;
        // fc-match always answers; only take a real emoji font
        path.to_lowercase().contains("emoji").then(|| std::fs::read(path).ok().map(|d| (d, 0))).flatten()
    });
    let data = |(bytes, index): (Vec<u8>, u32)| {
        let mut f = egui::FontData::from_owned(bytes);
        f.index = index;
        std::sync::Arc::new(f)
    };

    let mut fonts = egui::FontDefinitions::default();
    if let Some(e) = emoji {
        fonts.font_data.insert("color-emoji".into(), data(e));
        // right before egui's one-colour emoji font, so letters and digits still come from the text fonts
        for list in fonts.families.values_mut() {
            let at = list.iter().position(|f| f.contains("Emoji")).unwrap_or(list.len());
            list.insert(at, "color-emoji".into());
        }
    }
    let defaults = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let mut add = |name: &str, face: Option<(Vec<u8>, u32)>, family: FontFamily| {
        let mut list = vec![];
        if let Some(f) = face {
            fonts.font_data.insert(name.into(), data(f));
            list.push(name.to_string());
        }
        let base = if family == FontFamily::Monospace {
            fonts.families.get(&FontFamily::Monospace).cloned().unwrap_or_default()
        } else {
            defaults.clone()
        };
        list.extend(base);
        fonts.families.insert(family, list);
    };
    add("ui-regular", regular.clone(), FontFamily::Proportional);
    add("ui-bold", bold_face.or(regular), bold());
    add("ui-mono", mono, FontFamily::Monospace);
    ctx.set_fonts(fonts);
}

fn alias(lang: &str) -> &str {
    match lang {
        "" | "text" | "plaintext" => "txt",
        "javascript" | "node" => "js",
        "typescript" => "ts",
        "python" => "py",
        "rust" => "rs",
        "shell" | "bash" | "zsh" | "console" => "sh",
        "kotlin" => "kt",
        "golang" => "go",
        "yml" => "yaml",
        other => other,
    }
}

/// Mentions that notify a whole channel instead of one person.
pub fn is_special_mention(name: &str) -> bool {
    ["all", "channel", "here"].iter().any(|m| name.eq_ignore_ascii_case(m))
}

#[cfg(test)]
mod tests {
    /// `[a\_b](url)` arrives as three pieces of text; the link is one.
    #[test]
    fn link_text_stays_whole() {
        use pulldown_cmark::{Event, Parser};
        let mut spans = vec![];
        let url = Some("https://example.com/a_b".to_string());
        for e in Parser::new(r"[https://example.com/1xeArkK-\_aQzzx](https://example.com/a_b)") {
            if let Event::Text(t) = e {
                super::push_text(&mut spans, &t, super::Style::default(), &url);
            }
        }
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].0, "https://example.com/1xeArkK-_aQzzx");
        super::push_text(&mut spans, " more", super::Style::default(), &None);
        assert_eq!(spans.len(), 2, "plain text after it stays apart");
    }

    #[test]
    fn special_mentions() {
        assert!(super::is_special_mention("all"));
        assert!(super::is_special_mention("Here"));
        assert!(!super::is_special_mention("alice"));
    }
}

/// Right-click on a link: open it or copy it.
pub fn link_menu(resp: egui::Response, url: &str) -> egui::Response {
    resp.context_menu(|ui| {
        if ui.button("Open Link").clicked() {
            ui.ctx().open_url(egui::OpenUrl::new_tab(url));
            ui.close();
        }
        if ui.button("Copy Link").clicked() {
            ui.ctx().copy_text(url.to_string());
            ui.close();
        }
    });
    resp
}
