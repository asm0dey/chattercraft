//! Emoji names as Mattermost knows them, from Mattermost's own emoji list (see emoji_names.NOTICE).
//! The picture for a name is the server's `/static/emoji/<code>.png`, as in the web app; the
//! characters are the fallback while it loads.
use std::collections::HashMap;
use std::sync::OnceLock;

static NAMES: &str = include_str!("emoji_names.tsv");

fn table() -> &'static HashMap<&'static str, &'static str> {
    static T: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    T.get_or_init(|| NAMES.lines().filter_map(|l| l.split_once('\t')).collect())
}

/// The quick choices offered for a new reaction.
pub const QUICK: &[&str] = &["+1", "heart", "smile", "joy", "tada", "white_check_mark", "eyes", "pray", "fire", "rocket", "thinking_face", "-1"];

/// Code points as the server names its picture, e.g. `2639-fe0f`.
pub fn code(name: &str) -> Option<&'static str> {
    table().get(name).copied()
}

/// The characters for a name. Skin-tone modifiers are left out: egui draws one glyph per
/// character, so a tone would show as a separate swatch (the server picture keeps it).
pub fn glyph(name: &str) -> Option<String> {
    let s: String = code(name)?
        .split('-')
        .filter_map(|h| u32::from_str_radix(h, 16).ok())
        .filter(|c| !(0x1F3FB..=0x1F3FF).contains(c))
        .filter_map(char::from_u32)
        .collect();
    Some(s)
}

/// Names containing `query`, shortest first (for the reaction picker).
pub fn search(query: &str, limit: usize) -> Vec<&'static str> {
    let q = query.trim().to_lowercase();
    let mut v: Vec<&str> = table().keys().copied().filter(|n| n.contains(&q) && !n.contains("skin_tone")).collect();
    v.sort_by_key(|n| (!n.starts_with(&q), n.len(), *n));
    v.truncate(limit);
    v
}

/// Is this word a `:name:` code? Returns the name.
pub fn code_name(word: &str) -> Option<&str> {
    let n = word.strip_prefix(':')?.strip_suffix(':')?;
    (!n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || "_+-".contains(c))).then_some(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names() {
        assert_eq!(code("white_frowning_face"), Some("2639-fe0f"));
        assert_eq!(glyph("ok_hand_light_skin_tone").as_deref(), Some("👌"));
        assert_eq!(glyph("+1").as_deref(), Some("👍"));
        assert_eq!(code_name(":gift:"), Some("gift"));
        assert_eq!(code_name("10:30"), None);
        assert_eq!(search("frown", 3)[0], "frowning");
    }
}
