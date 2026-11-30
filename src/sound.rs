//! Notification sounds: the six the web app offers, from mattermost/mattermost
//! webapp/channels/src/sounds (Apache-2.0, see assets/sounds/NOTICE).

/// (name as kept in the user's `desktop_notification_sound`, mp3 bytes)
pub const SOUNDS: [(&str, &[u8]); 6] = [
    ("Bing", include_bytes!("../assets/sounds/bing.mp3")),
    ("Crackle", include_bytes!("../assets/sounds/crackle.mp3")),
    ("Down", include_bytes!("../assets/sounds/down.mp3")),
    ("Hello", include_bytes!("../assets/sounds/hello.mp3")),
    ("Ripple", include_bytes!("../assets/sounds/ripple.mp3")),
    ("Upstairs", include_bytes!("../assets/sounds/upstairs.mp3")),
];

/// Play a sound by name (unknown names play Bing, the web app's default) without waiting.
pub fn play(name: &str) {
    let bytes = SOUNDS.iter().find(|(n, _)| *n == name).unwrap_or(&SOUNDS[0]).1;
    std::thread::spawn(move || {
        // no sound device (or a broken one): stay quiet rather than fail
        let Ok(mut out) = rodio::DeviceSinkBuilder::open_default_sink() else { return };
        out.log_on_drop(false);
        if let Ok(player) = rodio::play(out.mixer(), std::io::Cursor::new(bytes)) {
            player.sleep_until_end();
        }
    });
}

#[cfg(test)]
mod tests {
    /// Every bundled sound decodes.
    #[test]
    fn sounds_decode() {
        for (name, bytes) in super::SOUNDS {
            assert!(rodio::Decoder::new(std::io::Cursor::new(bytes)).is_ok(), "{name}");
        }
    }
}
