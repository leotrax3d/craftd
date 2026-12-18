use std::{fs, path::PathBuf};

use super::*;

fn temp_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "craftd-props-{}",
        crate::auth::random_hex(8).expect("rnd")
    ));
    fs::create_dir_all(&dir).expect("mkdir");
    dir
}

const SAMPLE: &str = "#Minecraft server properties\n#Mon Jan 01 00:00:00 UTC 2024\nmotd=A \\u00A7aServer\\nline2\nmax-players = 20\n\n! other comment\nlevel-seed:\nlong=a\\\n    b\\\n  c\nspaced\\ key=v\nx=\\uD83D\\uDE00\n";

#[test]
fn unchanged_document_roundtrips_byte_for_byte() {
    for text in [SAMPLE, "", "a=b", "a=b\r\n#c\r\nd=e\r\n", "\n\n# only\n"] {
        let doc = Document::parse(text);
        let expect = if text.is_empty() || text.ends_with('\n') {
            text.to_string()
        } else {
            format!("{text}\n")
        };
        assert_eq!(doc.render(), expect, "{text:?}");
    }
}

#[test]
fn parses_java_properties_syntax() {
    let doc = Document::parse(SAMPLE);
    assert_eq!(doc.get("motd"), Some("A \u{a7}aServer\nline2"));
    assert_eq!(doc.get("max-players"), Some("20"));
    assert_eq!(doc.get("level-seed"), Some(""));
    assert_eq!(doc.get("long"), Some("abc"));
    assert_eq!(doc.get("spaced key"), Some("v"));
    assert_eq!(doc.get("x"), Some("\u{1f600}"));
    assert_eq!(doc.get("#Minecraft"), None);
    // Last duplicate wins.
    assert_eq!(Document::parse("a=1\na=2\n").get("a"), Some("2"));
}

#[test]
fn edits_touch_only_changed_keys_and_keep_order_and_comments() {
    let mut doc = Document::parse(SAMPLE);
    assert!(!doc.set("max-players", "20"));
    assert!(doc.set("max-players", "30"));
    assert!(doc.set("motd", "Caf\u{e9} \u{1f600}\nhi\\"));
    assert!(doc.set("brand-new", " x"));
    let out = doc.render();
    assert!(out.starts_with("#Minecraft server properties\n#Mon Jan 01"));
    assert!(out.contains("\nmax-players=30\n"));
    assert!(out.contains("\nmotd=Caf\\u00e9 \\ud83d\\ude00\\nhi\\\\\n"));
    assert!(out.contains("long=a\\\n    b\\\n  c\n"), "{out}");
    assert!(out.ends_with("brand-new=\\ x\n"));
    // Order of keys is unchanged.
    let keys: Vec<_> = Document::parse(&out)
        .pairs()
        .iter()
        .map(|(k, _)| k.to_string())
        .collect();
    assert_eq!(
        keys,
        [
            "motd",
            "max-players",
            "level-seed",
            "long",
            "spaced key",
            "x",
            "brand-new"
        ]
    );
    // What was written reads back identically.
    let again = Document::parse(&out);
    assert_eq!(again.get("motd"), Some("Caf\u{e9} \u{1f600}\nhi\\"));
    assert_eq!(again.get("brand-new"), Some(" x"));
}

#[test]
fn keeps_crlf_and_unreadable_lines() {
    let mut doc = Document::parse("a=1\r\nbad=\\u12\r\nb=2\r\n");
    assert!(doc.set("a", "9"));
    assert_eq!(doc.render(), "a=9\r\nbad=\\u12\r\nb=2\r\n");
    assert_eq!(doc.get("bad"), None);
}

#[test]
fn keys_are_escaped_when_written() {
    let mut doc = Document::default();
    doc.set("a b=c", "v");
    assert_eq!(doc.render(), "a\\ b\\=c=v\n");
    assert_eq!(Document::parse(&doc.render()).get("a b=c"), Some("v"));
}

fn update(fields: &[(&str, &str)], extra: &[(&str, &str)]) -> Update {
    Update {
        fields: fields
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        extra: extra
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
    }
}

#[test]
fn validation_of_known_fields() {
    let ok = |k, v| update(&[(k, v)], &[]).validate();
    assert_eq!(ok("difficulty", "hard"), Ok(()));
    assert_eq!(ok("pvp", "false"), Ok(()));
    assert_eq!(ok("view-distance", "32"), Ok(()));
    assert_eq!(ok("motd", "two\nlines"), Ok(()));
    assert_eq!(ok("level-name", "My World-2"), Ok(()));
    for (k, v) in [
        ("difficulty", "impossible"),
        ("pvp", "yes"),
        ("view-distance", "33"),
        ("view-distance", "+5"),
        ("max-players", "-1"),
        ("max-players", "1e3"),
        ("motd", "tab\there"),
        ("level-seed", "a\nb"),
        ("level-name", "../etc"),
        ("level-name", ".hidden"),
        ("level-name", "a/b"),
        ("level-name", ""),
    ] {
        assert!(
            matches!(ok(k, v), Err(UpdateError::Invalid { .. })),
            "{k}={v}"
        );
    }
    assert_eq!(
        ok("nope", "1"),
        Err(UpdateError::UnknownField("nope".into()))
    );
}

#[test]
fn managed_keys_are_rejected_everywhere() {
    for key in fields::MANAGED {
        assert_eq!(
            update(&[(key, "1")], &[]).validate(),
            Err(UpdateError::Managed(key.to_string()))
        );
        assert_eq!(
            update(&[], &[(key, "1")]).validate(),
            Err(UpdateError::Managed(key.to_string()))
        );
    }
}

#[test]
fn validation_of_extra_entries() {
    assert_eq!(update(&[], &[("my.key_1-x", "v")]).validate(), Ok(()));
    for (k, v) in [
        ("bad key", "v"),
        ("a=b", "v"),
        ("", "v"),
        ("motd", "v"),
        ("k", "line\nbreak"),
    ] {
        assert!(update(&[], &[(k, v)]).validate().is_err(), "{k:?}");
    }
    assert!(update(&[], &[("a", "1"), ("a", "2")]).validate().is_err());
}

#[test]
fn apply_sets_known_and_replaces_extra_but_never_touches_managed() {
    let mut doc = Document::parse(
        "server-port=25565\nrcon.password=secret\nmotd=x\nold-extra=1\nkeep=1\nenable-rcon=true\n",
    );
    let changed = update(&[("motd", "y")], &[("keep", "2"), ("new", "n")]).apply(&mut doc);
    assert_eq!(changed, ["keep", "motd", "new", "old-extra"]);
    let out = doc.render();
    assert_eq!(
        out,
        "server-port=25565\nrcon.password=secret\nmotd=y\nkeep=2\nenable-rcon=true\nnew=n\n"
    );
    // Same update again: nothing changes.
    assert!(update(&[("motd", "y")], &[("keep", "2"), ("new", "n")])
        .apply(&mut doc)
        .is_empty());
}

#[test]
fn file_edit_is_atomic_and_refuses_symlinks() {
    let dir = temp_dir();
    assert!(read(&dir).expect("read").is_none());
    let changed = edit(&dir, |d| (update(&[("pvp", "false")], &[]).apply(d), true)).expect("edit");
    assert_eq!(changed, ["pvp"]);
    assert_eq!(
        fs::read_to_string(dir.join("server.properties")).expect("read"),
        "pvp=false\n"
    );
    assert!(!dir.join(".server.properties.craftd-tmp").exists());

    let other = temp_dir();
    let outside = temp_dir().join("x.properties");
    fs::write(&outside, "a=b\n").expect("write");
    std::os::unix::fs::symlink(&outside, other.join("server.properties")).expect("link");
    assert!(matches!(
        read(&other),
        Err(FileError::Safe(SafeFileError::Unsafe))
    ));
    assert!(edit(&other, |_| ((), true)).is_err());
    assert_eq!(fs::read_to_string(&outside).expect("read"), "a=b\n");

    fs::write(other.join("bin.txt"), [0xff, 0xfe]).expect("write");
    let third = temp_dir();
    fs::write(third.join("server.properties"), [0xff, 0xfe]).expect("write");
    assert!(matches!(read(&third), Err(FileError::NotUtf8)));
}
