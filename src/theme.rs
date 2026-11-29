//! Colours of the signed-in user's Mattermost theme (preference category "theme"), so the app
//! looks like the web app the original shows; Denim (the default) until it is known.
use eframe::egui::Color32;
use std::sync::RwLock;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Theme {
    pub sidebar_bg: Color32,
    pub sidebar_text: Color32,
    pub sidebar_hover: Color32,
    pub active_border: Color32,
    pub sidebar_header_bg: Color32,
    pub sidebar_header_text: Color32,
    pub team_bar: Color32,
    pub online: Color32,
    pub mention_bg: Color32,
    pub mention_fg: Color32,
    pub center_bg: Color32,
    pub center_text: Color32,
    pub link: Color32,
    pub button_bg: Color32,
    pub button_text: Color32,
    pub error: Color32,
    pub separator: Color32,
    pub mention_highlight_bg: Color32,
    pub mention_highlight_link: Color32,
}

fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub const DENIM: Theme = Theme {
    sidebar_bg: Color32::from_rgb(0x1e, 0x32, 0x5c),
    sidebar_text: Color32::WHITE,
    sidebar_hover: Color32::from_rgb(0x28, 0x42, 0x7b),
    active_border: Color32::from_rgb(0x5d, 0x89, 0xea),
    sidebar_header_bg: Color32::from_rgb(0x19, 0x2a, 0x4d),
    sidebar_header_text: Color32::WHITE,
    team_bar: Color32::from_rgb(0x14, 0x21, 0x3e),
    online: Color32::from_rgb(0x3d, 0xb8, 0x87),
    mention_bg: Color32::WHITE,
    mention_fg: Color32::from_rgb(0x1e, 0x32, 0x5c),
    center_bg: Color32::WHITE,
    center_text: Color32::from_rgb(0x3f, 0x43, 0x50),
    link: Color32::from_rgb(0x38, 0x6f, 0xe5),
    button_bg: Color32::from_rgb(0x1c, 0x58, 0xd9),
    button_text: Color32::WHITE,
    error: Color32::from_rgb(0xd2, 0x4b, 0x4e),
    separator: Color32::from_rgb(0xcc, 0x8f, 0x00),
    mention_highlight_bg: Color32::from_rgb(0xff, 0xd4, 0x70),
    mention_highlight_link: Color32::from_rgb(0x1b, 0x1d, 0x22),
};

/// Onyx, Mattermost's dark theme, used before sign-in when dark mode is on.
pub fn onyx() -> Theme {
    Theme {
        sidebar_bg: rgb(0x202228),
        sidebar_hover: rgb(0x25262a),
        active_border: rgb(0x4a7ce8),
        sidebar_header_bg: rgb(0x24272d),
        team_bar: rgb(0x0b0c0e),
        online: rgb(0x3db887),
        mention_bg: rgb(0x4a7ce8),
        mention_fg: Color32::WHITE,
        center_bg: rgb(0x191b1f),
        center_text: rgb(0xdddfe4),
        link: rgb(0x5d89ea),
        button_bg: rgb(0x4a7ce8),
        error: rgb(0xda6c6e),
        separator: rgb(0x1adbdb),
        mention_highlight_bg: rgb(0x984063),
        mention_highlight_link: rgb(0xa4f4f4),
        ..DENIM
    }
}

fn parse_color(s: &str) -> Option<Color32> {
    let h = s.trim().strip_prefix('#')?;
    let h = if h.len() == 3 { h.chars().flat_map(|c| [c, c]).collect() } else { h.to_string() };
    u32::from_str_radix(h.get(..6)?, 16).ok().map(rgb)
}

impl Theme {
    /// From the theme preference value (a JSON object of `sidebarBg`, `centerChannelBg`, ...).
    pub fn from_json(value: &str) -> Option<Theme> {
        let v: serde_json::Value = serde_json::from_str(value).ok()?;
        let base = if v["type"].as_str() == Some("Onyx") { onyx() } else { DENIM };
        let c = |k: &str, d: Color32| v[k].as_str().and_then(parse_color).unwrap_or(d);
        Some(Theme {
            sidebar_bg: c("sidebarBg", base.sidebar_bg),
            sidebar_text: c("sidebarText", base.sidebar_text),
            sidebar_hover: c("sidebarTextHoverBg", base.sidebar_hover),
            active_border: c("sidebarTextActiveBorder", base.active_border),
            sidebar_header_bg: c("sidebarHeaderBg", base.sidebar_header_bg),
            sidebar_header_text: c("sidebarHeaderTextColor", base.sidebar_header_text),
            team_bar: c("sidebarTeamBarBg", base.team_bar),
            online: c("onlineIndicator", base.online),
            mention_bg: c("mentionBg", base.mention_bg),
            mention_fg: c("mentionColor", base.mention_fg),
            center_bg: c("centerChannelBg", base.center_bg),
            center_text: c("centerChannelColor", base.center_text),
            link: c("linkColor", base.link),
            button_bg: c("buttonBg", base.button_bg),
            button_text: c("buttonColor", base.button_text),
            error: c("errorTextColor", base.error),
            separator: c("newMessageSeparator", base.separator),
            mention_highlight_bg: c("mentionHighlightBg", base.mention_highlight_bg),
            mention_highlight_link: c("mentionHighlightLink", base.mention_highlight_link),
        })
    }

    pub fn is_dark(&self) -> bool {
        let [r, g, b, _] = self.center_bg.to_array();
        (0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32) < 128.0
    }
}

static CURRENT: RwLock<Theme> = RwLock::new(DENIM);

/// The theme being drawn now.
pub fn th() -> Theme {
    *CURRENT.read().unwrap()
}

pub fn set(t: Theme) {
    *CURRENT.write().unwrap() = t;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parse() {
        let t = Theme::from_json(r##"{"type":"Onyx","sidebarBg":"#202228","centerChannelBg":"#191b1f","linkColor":"#5D89EA"}"##).unwrap();
        assert_eq!(t.center_bg, rgb(0x191b1f));
        assert_eq!(t.link, rgb(0x5d89ea));
        assert!(t.is_dark());
        assert!(!DENIM.is_dark());
        assert_eq!(parse_color("#fff"), Some(Color32::WHITE));
    }
}
