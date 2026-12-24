use subtitle_crew::qa::{language::validate, Term};

#[test]
fn synthetic_language_cases() {
    for (source, target) in [
        ("Hello there", "Hello there"),
        ("Hello there", "你好there"),
        ("Ram", "Ram"),
        ("Bharat", "Bharat"),
        ("Hello", "Goodbye"),
    ] {
        assert!(validate(source, target, &[]).is_err());
    }
    for (source, target) in [
        ("<i>Hello</i>", "<i>你好</i>"),
        ("12?!", "12?!"),
        ("NASA", "NASA"),
        ("See https://example.org", "見 https://example.org"),
        ("Ram", "羅摩"),
    ] {
        assert!(validate(source, target, &[]).is_ok());
    }
    let terms = [Term {
        source: "WiFi".into(),
        preferred: "WiFi".into(),
        aliases: vec![],
        forbidden: vec![],
    }];
    assert!(validate("WiFi", "WiFi", &terms).is_ok());
}

#[test]
fn uppercase_and_missing_words_are_detected() {
    for (source, target) in [
        ("HELLO", "HELLO"),
        ("NO!", "NO!"),
        ("I am HERE", "我 HERE"),
        ("Hello", "??"),
        ("Hello", "こんにちは"),
        ("Hello 12", "12"),
    ] {
        assert!(validate(source, target, &[]).is_err());
    }
    for (source, target) in [
        ("AI", "AI"),
        ("NASA", "NASA"),
        ("Visit https://example.org", "前往 https://example.org。"),
        ("??", "??"),
    ] {
        assert!(validate(source, target, &[]).is_ok());
    }
}

#[test]
fn fallback_does_not_accept_untranslated_text() {
    use subtitle_crew::{model::Cue, qa::ai::review_with};
    let cue = Cue {
        id: 1,
        original: "Hello".into(),
        translation: "Hello".into(),
        ..Default::default()
    };
    assert!(review_with("review", &[cue], &[1], &[], &[], &mut |_| Ok("PASS".into())).is_err());
}

#[test]
fn term_aware_cache_does_not_report_language() {
    use subtitle_crew::{
        model::Cue,
        qa::{cache::Cache, extra::Options},
    };
    let cues = [Cue {
        id: 1,
        original: "WiFi".into(),
        translation: "WiFi".into(),
        end_ms: 1000,
        ..Default::default()
    }];
    let terms = [Term {
        source: "WiFi".into(),
        preferred: "WiFi".into(),
        aliases: vec![],
        forbidden: vec![],
    }];
    let mut cache = Cache::default();
    assert!(!cache
        .refresh(&cues, &terms, &Options::default())
        .findings
        .iter()
        .any(|finding| finding.code == "language"));
    assert!(cache
        .refresh(&cues, &[], &Options::default())
        .findings
        .iter()
        .any(|finding| finding.code == "language"));
}

#[test]
fn retained_foreign_text_does_not_hide_omissions() {
    for (source, target) in [
        ("Visit https://example.org", "https://example.org"),
        ("NASA is launching tomorrow", "NASA"),
    ] {
        assert!(validate(source, target, &[]).is_err());
    }
    for (source, target) in [
        ("https://example.org", "https://example.org"),
        ("NASA", "NASA"),
        ("Ram", "羅摩"),
    ] {
        assert!(validate(source, target, &[]).is_ok());
    }
    use subtitle_crew::{model::Cue, qa::ai::review_with};
    let cue = Cue {
        id: 1,
        original: "NASA is launching tomorrow".into(),
        translation: "NASA".into(),
        ..Default::default()
    };
    assert!(review_with("review", &[cue], &[1], &[], &[], &mut |_| Ok("PASS".into())).is_err());
    let term = Term {
        source: "Ram".into(),
        preferred: "羅摩".into(),
        aliases: vec![],
        forbidden: vec![],
    };
    assert!(validate("Ram", "羅摩", &[term]).is_ok());
}

#[test]
fn preserved_codes_and_music_are_bounded() {
    for (source, target) in [
        ("Use X42 now", "現在用 X42"),
        ("Press A now", "現在按 A"),
        ("Use AirPlay now", "現在用 AirPlay"),
        ("Call BCD now", "現在呼叫 BCD"),
        ("[playing \"Blue Sky\"]", "［播放「Blue Sky」］"),
    ] {
        assert!(
            validate(source, target, &[]).is_ok(),
            "{source} -> {target}"
        );
    }
    for (source, target) in [
        ("Use X42 now", "現在用 X43"),
        ("Use X42 now", "現在用 x42"),
        ("Use AX42 now", "現在用 X42"),
        ("I am HERE", "我 HERE"),
        ("Say HELLO", "說 HELLO"),
        ("Say NO", "說 NO"),
        ("Use X42 now", "X42"),
        ("He said \"Blue Sky\"", "他說「Blue Sky」"),
        ("[playing \"Blue Sky\"]", "［播放「Blue Sea」］"),
        ("Use AirPlay now", "現在用 AirPlay please"),
    ] {
        assert!(
            validate(source, target, &[]).is_err(),
            "{source} -> {target}"
        );
    }
}

#[test]
fn playback_and_hyphenated_codes_are_exact() {
    for (source, target) in [
        ("[\"Blue Sky\" playing]", "[播放〈Blue Sky〉]"),
        ("[\"Blue Sky\" playing]", "[\"《Blue Sky》播放中\"]"),
        ("Use X-113 now", "使用 X-113"),
        ("Check FYBOS and RFID now", "檢查 FYBOS 和 RFID"),
    ] {
        assert!(
            validate(source, target, &[]).is_ok(),
            "{source} -> {target}"
        );
    }
    for (source, target) in [
        ("[\"Blue Sky\" playing]", "[播放〈Blue Sky〉 please]"),
        ("[\"Blue Sky\" playing]", "[播放〈Blue Sea〉]"),
        ("Use X-113 now", "使用 X-114"),
        ("Do STOP now", "現在 STOP"),
        ("I NEED HELP", "我 HELP"),
        ("left I am", "離開 I"),
        ("a book", "一本 a"),
        ("Do KILL now", "現在 KILL"),
    ] {
        assert!(
            validate(source, target, &[]).is_err(),
            "{source} -> {target}"
        );
    }
}

#[test]
fn hyphenated_initial_is_not_an_untranslated_word() {
    for (source, target) in [("Use X-ray", "使用 X光"), ("Wear T-shirt", "穿 T恤")] {
        assert!(
            validate(source, target, &[]).is_ok(),
            "{source} -> {target}"
        );
    }
    for (source, target) in [
        ("Use X-ray", "使用 X-ray"),
        ("Use X-ray", "使用 ray"),
        ("Use X-113", "使用 X"),
        ("Use A-word", "使用 A"),
        ("Use I-word", "使用 I"),
        ("Use ABC-foo", "使用 ABC-foo"),
    ] {
        assert!(
            validate(source, target, &[]).is_err(),
            "{source} -> {target}"
        );
    }
}

#[test]
fn plural_brand_requires_exact_case_and_single_suffix() {
    assert!(validate("Use AirPlays now", "使用 AirPlay", &[]).is_ok());
    for (source, target) in [
        ("Use AirPlays now", "AirPlay"),
        ("Use AirPlays now", "使用 airPlay"),
        ("Use AirPlayss now", "使用 AirPlay"),
        ("Use AirPlay9s now", "使用 AirPlay9"),
        ("Use codes now", "使用 code"),
        ("Use BCDs now", "使用 BCD"),
        ("Use AirPlaysExtra now", "使用 AirPlay"),
    ] {
        assert!(
            validate(source, target, &[]).is_err(),
            "{source} -> {target}"
        );
    }
}
