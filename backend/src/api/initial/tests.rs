use std::fs;

use super::*;
use crate::properties::Document;

fn temp_dir() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "craftd-initial-{}",
        crate::auth::random_hex(8).expect("rnd")
    ));
    fs::create_dir_all(&dir).expect("mkdir");
    dir
}

fn gameplay() -> GameplaySettings {
    GameplaySettings {
        gamemode: Some(Gamemode::Creative),
        difficulty: Some(Difficulty::Hard),
        hardcore: Some(true),
        pvp: Some(false),
        max_players: Some(8),
        view_distance: Some(12),
        simulation_distance: Some(6),
        allow_flight: Some(true),
        spawn_protection: Some(0),
        command_blocks: Some(true),
    }
}

fn get<'a>(props: &'a [(&'static str, String)], key: &str) -> Option<&'a str> {
    props
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v.as_str())
}

#[test]
fn color_codes_are_converted() {
    assert_eq!(
        convert_color_codes("&aGreen &lBold&r &x"),
        "§aGreen §lBold§r &x"
    );
    assert_eq!(convert_color_codes("Fish & chips"), "Fish & chips");
    assert_eq!(convert_color_codes("A&"), "A&");
    assert_eq!(convert_color_codes("§cAlready"), "§cAlready");
}

#[test]
fn settings_become_properties() {
    let world = WorldSettings {
        level_name: Some("my world".into()),
        seed: Some(" 12345 ".into()),
        world_type: Some(WorldType::LargeBiomes),
        generate_structures: Some(false),
    };
    let access = AccessSettings {
        online_mode: Some(false),
        whitelist: Some(true),
        ..Default::default()
    };
    let p = properties(
        Some("&6Hello\nsecond"),
        Some(&world),
        Some(&gameplay()),
        Some(&access),
    )
    .expect("valid");
    for (key, value) in [
        ("motd", "§6Hello\nsecond"),
        ("level-name", "my world"),
        ("level-seed", "12345"),
        ("level-type", "minecraft:large_biomes"),
        ("generate-structures", "false"),
        ("gamemode", "creative"),
        ("difficulty", "hard"),
        ("hardcore", "true"),
        ("pvp", "false"),
        ("max-players", "8"),
        ("view-distance", "12"),
        ("simulation-distance", "6"),
        ("allow-flight", "true"),
        ("spawn-protection", "0"),
        ("enable-command-block", "true"),
        ("online-mode", "false"),
        ("white-list", "true"),
        ("enforce-whitelist", "true"),
    ] {
        assert_eq!(get(&p, key), Some(value), "{key}");
    }
    // Nothing managed by craftd, nothing unrequested.
    assert!(p.iter().all(|(k, _)| !fields::is_managed(k)));
    assert!(properties(None, None, None, None)
        .expect("valid")
        .is_empty());
    let off = AccessSettings {
        whitelist: Some(false),
        ..Default::default()
    };
    assert!(properties(None, None, None, Some(&off))
        .expect("valid")
        .is_empty());
    // An empty description or seed keeps the defaults.
    let blank = WorldSettings {
        seed: Some("  ".into()),
        ..Default::default()
    };
    assert!(properties(Some("  "), Some(&blank), None, None)
        .expect("valid")
        .is_empty());
}

#[test]
fn values_outside_the_rules_are_refused() {
    let g = |f: fn(&mut GameplaySettings)| {
        let mut g = GameplaySettings::default();
        f(&mut g);
        properties(None, None, Some(&g), None)
    };
    assert!(g(|g| g.view_distance = Some(2)).is_err());
    assert!(g(|g| g.view_distance = Some(33)).is_err());
    assert!(g(|g| g.simulation_distance = Some(0)).is_err());
    assert!(g(|g| g.max_players = Some(100_001)).is_err());
    assert!(g(|g| g.spawn_protection = Some(30_000_000)).is_err());
    assert!(g(|g| g.view_distance = Some(3)).is_ok());
    assert!(g(|g| g.max_players = Some(0)).is_ok());

    let w = |level: &str, seed: &str| {
        let w = WorldSettings {
            level_name: Some(level.into()),
            seed: Some(seed.into()),
            ..Default::default()
        };
        properties(None, Some(&w), None, None)
    };
    for bad in [
        "",
        "../x",
        "a/b",
        ".hidden",
        "wörld",
        &"x".repeat(65),
        "a\nb",
    ] {
        assert!(w(bad, "").is_err(), "{bad:?}");
    }
    assert!(w("world_nether-1.2", "").is_ok());
    assert!(w("world", "line\nbreak").is_err());
    assert!(w("world", &"9".repeat(129)).is_err());
    assert!(w("world", "-8765 \u{e4}\u{f6}").is_ok());
    // MOTD: at most 200 characters, no control characters except newlines.
    assert!(properties(Some(&"m".repeat(201)), None, None, None).is_err());
    assert!(properties(Some("a\u{0}b"), None, None, None).is_err());
}

#[test]
fn enums_come_from_allowlists() {
    let parse = |v: serde_json::Value| serde_json::from_value::<GameplaySettings>(v);
    assert!(parse(serde_json::json!({"gamemode": "hardcore"})).is_err());
    assert!(parse(serde_json::json!({"difficulty": "impossible"})).is_err());
    assert!(parse(serde_json::json!({"view_distance": -1})).is_err());
    let world = |v: serde_json::Value| serde_json::from_value::<WorldSettings>(v);
    assert!(world(serde_json::json!({"world_type": "minecraft:flat\nx=1"})).is_err());
    assert!(world(serde_json::json!({"world_type": "flat"})).is_ok());
}

#[test]
fn names_are_cleaned() {
    let list =
        |names: &[&str]| clean_names(&names.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    assert_eq!(
        list(&[" Notch ", "notch", "Jeb_"]).expect("ok"),
        ["Notch", "Jeb_"]
    );
    for bad in [
        "ab",
        "a b c",
        "x;op",
        "../etc",
        "na\nme",
        "waytoolongnameforminecraft",
        "",
    ] {
        assert!(list(&[bad]).is_err(), "{bad:?}");
    }
    let many: Vec<String> = (0..21).map(|i| format!("Player{i:02}")).collect();
    assert!(clean_names(&many).is_err());
    assert!(clean_names(&many[..20]).is_ok());
}

#[test]
fn files_are_written_before_the_first_start() {
    let dir = temp_dir();
    let png = icon::normalize(&{
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(64, 64, image::Rgba([9, 9, 9, 255]))
            .write_to(&mut out, image::ImageFormat::Png)
            .expect("png");
        out.into_inner()
    })
    .expect("icon");
    let player = |n: u128, name: &str| Player {
        uuid: Uuid::from_u128(n),
        name: name.to_string(),
    };
    let prepared = Prepared {
        properties: vec![
            ("motd", "§aHi".to_string()),
            ("max-players", "5".to_string()),
        ],
        icon: Some(png.clone()),
        ops: vec![player(1, "Alice")],
        whitelist: vec![player(1, "Alice"), player(2, "Bob")],
    };
    prepared.write(&dir, 0).expect("write");

    assert_eq!(fs::read(dir.join("server-icon.png")).expect("icon"), png);
    let doc = Document::parse(&fs::read_to_string(dir.join("server.properties")).expect("props"));
    assert_eq!(doc.get("motd"), Some("§aHi"));
    assert_eq!(doc.get("max-players"), Some("5"));
    // Non-ASCII text is stored escaped, as the properties editor does.
    assert!(fs::read_to_string(dir.join("server.properties"))
        .expect("props")
        .contains("motd=\\u00a7aHi"));

    let ops: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(dir.join("ops.json")).expect("ops"))
            .expect("json");
    assert_eq!(ops[0]["name"], "Alice");
    assert_eq!(ops[0]["uuid"], "00000000-0000-0000-0000-000000000001");
    assert_eq!(ops[0]["level"], 4);
    let wl: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(dir.join("whitelist.json")).expect("wl"))
            .expect("json");
    assert_eq!(wl.as_array().expect("array").len(), 2);
    assert_eq!(wl[1]["name"], "Bob");
}

#[test]
fn nothing_is_written_when_there_is_nothing_to_write() {
    let dir = temp_dir();
    Prepared::default().write(&dir, 0).expect("write");
    assert_eq!(fs::read_dir(&dir).expect("dir").count(), 0);
}

#[test]
fn summary_names_what_was_set_but_no_values() {
    let prepared = Prepared {
        properties: vec![("motd", "secret text".to_string())],
        icon: Some(vec![1]),
        ops: vec![Player {
            uuid: Uuid::nil(),
            name: "Alice".into(),
        }],
        whitelist: vec![],
    };
    let s = prepared.summary();
    assert_eq!(s, "properties: motd; icon; ops: Alice");
    assert!(!s.contains("secret"));
}
