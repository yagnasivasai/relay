use super::TerminalFont;

#[test]
fn migrated_font_preference_uses_cascadia_mono() {
    for saved in [r#""consolas""#, r#""cascadia_mono_nf""#] {
        let font = serde_json::from_str::<TerminalFont>(saved).unwrap();
        assert_eq!(font, TerminalFont::CascadiaMono);
        assert_eq!(serde_json::to_string(&font).unwrap(), r#""cascadia_mono""#);
    }
}

#[test]
fn migrated_jetbrains_preference_uses_regular_family() {
    let font = serde_json::from_str::<TerminalFont>(r#""jet_brains_mono_nl""#).unwrap();
    assert_eq!(font, TerminalFont::JetBrainsMono);
    assert_eq!(font.family(), "JetBrains Mono");
}
