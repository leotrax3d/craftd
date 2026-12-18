//! Filesystem tests for the file manager: symlinks, races, archives.

use std::{
    io::{Cursor, Write},
    os::unix::fs::{symlink, PermissionsExt},
    path::PathBuf,
};

use super::{
    fs::{self, FileKind},
    unzip::{self, Limits},
    FileError, RelPath, Root,
};

struct Dirs {
    base: PathBuf,
    root: PathBuf,
    outside: PathBuf,
}

impl Drop for Dirs {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

/// A server root and a sibling "outside" directory holding a secret.
fn dirs() -> Dirs {
    let base = std::env::temp_dir().join(format!(
        "craftd-files-{}",
        crate::auth::random_hex(8).expect("rnd")
    ));
    let root = base.join("root");
    let outside = base.join("outside");
    std::fs::create_dir_all(&root).expect("mkdir");
    std::fs::create_dir_all(&outside).expect("mkdir");
    std::fs::write(outside.join("secret.txt"), "top secret").expect("write");
    Dirs {
        base,
        root,
        outside,
    }
}

fn p(s: &str) -> RelPath {
    RelPath::parse(s).expect("valid path")
}

fn open(d: &Dirs) -> Root {
    Root::open(&d.root).expect("root")
}

fn outside_untouched(d: &Dirs) {
    let names: Vec<_> = std::fs::read_dir(&d.outside)
        .expect("read")
        .map(|e| e.expect("entry").file_name())
        .collect();
    assert_eq!(names, ["secret.txt"], "files appeared outside the root");
    assert_eq!(
        std::fs::read_to_string(d.outside.join("secret.txt")).expect("read"),
        "top secret"
    );
}

#[test]
fn basic_operations() {
    let d = dirs();
    let root = open(&d);
    fs::mkdir(&root, &p("plugins")).expect("mkdir");
    assert!(matches!(
        fs::mkdir(&root, &p("plugins")),
        Err(FileError::Exists)
    ));
    fs::write_text(&root, &p("plugins/config.yml"), b"a: 1\n").expect("write");
    let (text, _) = fs::read_text(&root, &p("plugins/config.yml")).expect("read");
    assert_eq!(text, "a: 1\n");

    // Overwrite keeps the mode.
    let file = d.root.join("plugins/config.yml");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).expect("chmod");
    fs::write_text(&root, &p("plugins/config.yml"), b"a: 2\n").expect("write");
    let mode = std::fs::metadata(&file).expect("meta").permissions().mode();
    assert_eq!(mode & 0o777, 0o600);

    let (entries, truncated) = fs::list(&root, &p("plugins")).expect("list");
    assert!(!truncated);
    assert_eq!(entries.len(), 1, "no temp files left: {entries:?}");
    assert_eq!(entries[0].name, "config.yml");
    assert_eq!(entries[0].size, 5);

    fs::rename(&root, &p("plugins/config.yml"), &p("config.yml")).expect("move");
    assert!(d.root.join("config.yml").is_file());
    fs::write_text(&root, &p("other.yml"), b"").expect("write");
    assert!(matches!(
        fs::rename(&root, &p("other.yml"), &p("config.yml")),
        Err(FileError::Exists)
    ));
    assert!(matches!(
        fs::rename(&root, &p("plugins"), &p("plugins/sub")),
        Err(FileError::InvalidPath(_))
    ));
    fs::delete(&root, &p("plugins")).expect("delete");
    assert!(!d.root.join("plugins").exists());
    assert!(matches!(
        fs::delete(&root, &p("plugins")),
        Err(FileError::NotFound)
    ));
    // The root itself can be neither deleted nor renamed.
    assert!(matches!(
        fs::delete(&root, &RelPath::default()),
        Err(FileError::InvalidPath(_))
    ));
    assert!(fs::rename(&root, &RelPath::default(), &p("x")).is_err());
}

#[test]
fn editor_refuses_binary_and_large_files() {
    let d = dirs();
    let root = open(&d);
    std::fs::write(d.root.join("bin.dat"), [0xff, 0xfe, 0x00]).expect("write");
    assert!(matches!(
        fs::read_text(&root, &p("bin.dat")),
        Err(FileError::NotText)
    ));
    std::fs::write(d.root.join("nul.txt"), "a\0b").expect("write");
    assert!(matches!(
        fs::read_text(&root, &p("nul.txt")),
        Err(FileError::NotText)
    ));
    let big = vec![b'a'; super::MAX_EDIT_BYTES as usize + 1];
    std::fs::write(d.root.join("big.txt"), big).expect("write");
    assert!(matches!(
        fs::read_text(&root, &p("big.txt")),
        Err(FileError::TooLarge)
    ));
    std::fs::create_dir(d.root.join("dir")).expect("mkdir");
    assert!(matches!(
        fs::read_text(&root, &p("dir")),
        Err(FileError::NotAFile)
    ));
}

#[test]
fn fifo_is_listed_but_never_opened() {
    let d = dirs();
    let root = open(&d);
    rustix::fs::mknodat(
        root.fd(),
        "pipe",
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::from_raw_mode(0o644),
        0,
    )
    .expect("mkfifo");
    // Would block forever without O_NONBLOCK.
    assert!(matches!(
        fs::read_text(&root, &p("pipe")),
        Err(FileError::NotAFile)
    ));
    let (entries, _) = fs::list(&root, &RelPath::default()).expect("list");
    assert_eq!(entries[0].kind, FileKind::Other);
}

#[test]
fn file_symlink_to_outside_is_never_followed() {
    let d = dirs();
    let root = open(&d);
    symlink(d.outside.join("secret.txt"), d.root.join("link.txt")).expect("symlink");

    let (entries, _) = fs::list(&root, &RelPath::default()).expect("list");
    assert_eq!(entries[0].kind, FileKind::Symlink);
    assert_eq!(entries[0].size, 0);

    assert!(matches!(
        fs::read_text(&root, &p("link.txt")),
        Err(FileError::Symlink)
    ));
    assert!(matches!(
        fs::open_file(&root, &p("link.txt")),
        Err(FileError::Symlink)
    ));
    assert!(matches!(
        fs::write_text(&root, &p("link.txt"), b"pwned"),
        Err(FileError::Symlink)
    ));
    assert!(matches!(
        fs::prepare_upload(&root, &RelPath::default(), "link.txt", true),
        Err(FileError::Exists)
    ));
    // Deleting removes the link only.
    fs::delete(&root, &p("link.txt")).expect("delete");
    assert!(d.root.join("link.txt").symlink_metadata().is_err());
    outside_untouched(&d);
}

#[test]
fn symlink_inside_root_is_not_followed_either() {
    let d = dirs();
    let root = open(&d);
    std::fs::write(d.root.join("real.txt"), "x").expect("write");
    symlink("real.txt", d.root.join("alias.txt")).expect("symlink");
    assert!(matches!(
        fs::read_text(&root, &p("alias.txt")),
        Err(FileError::Symlink)
    ));
}

#[test]
fn dir_symlink_to_outside_is_never_followed() {
    let d = dirs();
    let root = open(&d);
    symlink(&d.outside, d.root.join("linkdir")).expect("symlink");

    assert!(matches!(
        fs::list(&root, &p("linkdir")),
        Err(FileError::Symlink)
    ));
    assert!(matches!(
        fs::read_text(&root, &p("linkdir/secret.txt")),
        Err(FileError::Symlink)
    ));
    assert!(matches!(
        fs::write_text(&root, &p("linkdir/new.txt"), b"x"),
        Err(FileError::Symlink)
    ));
    assert!(matches!(
        fs::mkdir(&root, &p("linkdir/new")),
        Err(FileError::Symlink)
    ));
    assert!(matches!(
        fs::prepare_upload(&root, &p("linkdir"), "up.jar", false),
        Err(FileError::Symlink)
    ));
    assert!(matches!(
        fs::rename(&root, &p("linkdir/secret.txt"), &p("stolen.txt")),
        Err(FileError::Symlink)
    ));
    assert!(matches!(
        fs::delete(&root, &p("linkdir/secret.txt")),
        Err(FileError::Symlink)
    ));
    // Renaming and deleting the link itself is fine and stays inside.
    fs::rename(&root, &p("linkdir"), &p("renamed")).expect("rename link");
    fs::delete(&root, &p("renamed")).expect("delete link");
    outside_untouched(&d);
}

#[test]
fn intermediate_dir_symlink_is_refused() {
    let d = dirs();
    let root = open(&d);
    std::fs::create_dir_all(d.root.join("a")).expect("mkdir");
    std::fs::create_dir_all(d.outside.join("c")).expect("mkdir");
    symlink(&d.outside, d.root.join("a/b")).expect("symlink");
    for path in ["a/b/secret.txt", "a/b/c/x.txt"] {
        assert!(matches!(
            fs::read_text(&root, &p(path)),
            Err(FileError::Symlink)
        ));
        assert!(matches!(
            fs::write_text(&root, &p(path), b"x"),
            Err(FileError::Symlink)
        ));
    }
    assert!(matches!(
        fs::list(&root, &p("a/b/c")),
        Err(FileError::Symlink)
    ));
    std::fs::remove_dir(d.outside.join("c")).expect("rmdir");
    outside_untouched(&d);
}

#[test]
fn recursive_delete_does_not_descend_into_symlinks() {
    let d = dirs();
    let root = open(&d);
    std::fs::create_dir_all(d.root.join("world/region")).expect("mkdir");
    std::fs::write(d.root.join("world/region/r.0.0.mca"), "x").expect("write");
    symlink(&d.outside, d.root.join("world/escape")).expect("symlink");
    symlink(d.outside.join("secret.txt"), d.root.join("world/region/s")).expect("symlink");
    fs::delete(&root, &p("world")).expect("delete");
    assert!(!d.root.join("world").exists());
    outside_untouched(&d);
}

#[test]
fn root_symlink_is_refused() {
    let d = dirs();
    let link = d.base.join("rootlink");
    symlink(&d.outside, &link).expect("symlink");
    assert!(matches!(Root::open(&link), Err(FileError::RootInvalid)));
}

/// A directory is swapped for a symlink to the outside over and over while
/// it is read through. Every read must either see the inside file or fail;
/// it must never return the outside secret.
#[test]
fn symlink_swap_race_never_escapes() {
    let d = dirs();
    let root = open(&d);
    let real = d.root.join("real");
    std::fs::create_dir(&real).expect("mkdir");
    std::fs::write(real.join("secret.txt"), "inside").expect("write");
    let evil = d.root.join("evil");
    symlink(&d.outside, &evil).expect("symlink");
    let target = d.root.join("dir");
    std::fs::rename(&real, &target).expect("rename");

    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flipper = {
        let (stop, target, real, evil) = (stop.clone(), target.clone(), real.clone(), evil.clone());
        std::thread::spawn(move || {
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                // dir -> real, evil -> dir, (read), dir -> evil, real -> dir
                let _ = std::fs::rename(&target, &real);
                let _ = std::fs::rename(&evil, &target);
                let _ = std::fs::rename(&target, &evil);
                let _ = std::fs::rename(&real, &target);
            }
        })
    };
    let mut inside = 0;
    for _ in 0..5000 {
        match fs::read_text(&root, &p("dir/secret.txt")) {
            Ok((text, _)) => {
                assert_eq!(text, "inside", "read escaped the root");
                inside += 1;
            }
            Err(FileError::Symlink | FileError::NotFound | FileError::NotADirectory) => {}
            Err(e) => panic!("unexpected error: {e}"),
        }
        // Writes through the link must fail; inside the real dir they may succeed.
        let _ = fs::write_text(&root, &p("dir/written.txt"), b"x");
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    flipper.join().expect("join");
    assert!(inside > 0, "the race test never read the file");
    outside_untouched(&d);
}

// ---------------------------------------------------------------- archives

enum Item<'a> {
    File(&'a str, &'a [u8]),
    Dir(&'a str),
    Symlink(&'a str, &'a str),
}

fn zip_bytes(items: &[Item<'_>], method: zip::CompressionMethod) -> Vec<u8> {
    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default().compression_method(method);
    for item in items {
        match item {
            Item::File(name, data) => {
                w.start_file(*name, opts).expect("start");
                w.write_all(data).expect("write");
            }
            Item::Dir(name) => w.add_directory(*name, opts).expect("dir"),
            Item::Symlink(name, target) => w.add_symlink(*name, *target, opts).expect("symlink"),
        }
    }
    w.finish().expect("finish").into_inner()
}

fn write_zip(d: &Dirs, name: &str, items: &[Item<'_>]) {
    let bytes = zip_bytes(items, zip::CompressionMethod::Deflated);
    std::fs::write(d.root.join(name), bytes).expect("write zip");
}

fn extract(root: &Root, name: &str) -> Result<unzip::Stats, FileError> {
    unzip::extract(root, &p(name), &RelPath::default(), Limits::default())
}

#[test]
fn extracts_valid_archive() {
    let d = dirs();
    let root = open(&d);
    write_zip(
        &d,
        "pack.zip",
        &[
            Item::Dir("mods/"),
            Item::File("mods/a.jar", b"jar"),
            Item::File("config/deep/b.toml", b"x = 1"),
        ],
    );
    let stats = extract(&root, "pack.zip").expect("extract");
    assert_eq!((stats.files, stats.dirs, stats.bytes), (2, 1, 8));
    assert_eq!(
        std::fs::read_to_string(d.root.join("config/deep/b.toml")).expect("read"),
        "x = 1"
    );
    // A second run would overwrite: refused, nothing changed.
    std::fs::write(d.root.join("mods/a.jar"), "mine").expect("write");
    assert!(matches!(extract(&root, "pack.zip"), Err(FileError::Exists)));
    assert_eq!(
        std::fs::read_to_string(d.root.join("mods/a.jar")).expect("read"),
        "mine"
    );
}

#[test]
fn zip_slip_entries_are_refused() {
    for evil in [
        "../evil.txt",
        "../../outside/evil.txt",
        "a/../../evil.txt",
        "/tmp/craftd-evil.txt",
        "..\\evil.txt",
        "a\\..\\..\\evil.txt",
        "./x",
    ] {
        let d = dirs();
        let root = open(&d);
        write_zip(
            &d,
            "slip.zip",
            &[Item::File("ok.txt", b"ok"), Item::File(evil, b"pwned")],
        );
        let res = extract(&root, "slip.zip");
        assert!(
            matches!(res, Err(FileError::ArchiveRefused(_))),
            "{evil}: {res:?}"
        );
        // Checked before anything is written.
        assert!(!d.root.join("ok.txt").exists(), "{evil}");
        outside_untouched(&d);
    }
    assert!(!std::path::Path::new("/tmp/craftd-evil.txt").exists());
}

#[test]
fn symlink_entries_are_refused() {
    let d = dirs();
    let root = open(&d);
    let target = d.outside.to_string_lossy().to_string();
    write_zip(
        &d,
        "link.zip",
        &[
            Item::Symlink("mods", &target),
            Item::File("mods/evil.jar", b"pwned"),
        ],
    );
    assert!(matches!(
        extract(&root, "link.zip"),
        Err(FileError::ArchiveRefused(_))
    ));
    assert!(d.root.join("mods").symlink_metadata().is_err());
    outside_untouched(&d);
}

#[test]
fn existing_symlink_in_destination_is_not_followed() {
    let d = dirs();
    let root = open(&d);
    symlink(&d.outside, d.root.join("mods")).expect("symlink");
    write_zip(&d, "pack.zip", &[Item::File("mods/evil.jar", b"pwned")]);
    assert!(matches!(
        extract(&root, "pack.zip"),
        Err(FileError::Symlink)
    ));
    outside_untouched(&d);
}

#[test]
fn zip_bombs_are_refused() {
    let d = dirs();
    let root = open(&d);
    // 20 MiB of zeros deflate to a few KiB: ratio far above the limit.
    let zeros = vec![0u8; 20 * 1024 * 1024];
    write_zip(&d, "bomb.zip", &[Item::File("zeros.bin", &zeros)]);
    assert!(
        std::fs::metadata(d.root.join("bomb.zip"))
            .expect("meta")
            .len()
            < 1024 * 1024
    );
    assert!(matches!(
        extract(&root, "bomb.zip"),
        Err(FileError::ArchiveTooLarge)
    ));
    assert!(!d.root.join("zeros.bin").exists());

    // Total size limit (stored, so the ratio is 1).
    let data = vec![1u8; 4096];
    let bytes = zip_bytes(
        &[Item::File("a", &data), Item::File("b", &data)],
        zip::CompressionMethod::Stored,
    );
    std::fs::write(d.root.join("big.zip"), bytes).expect("write");
    let limits = Limits {
        max_total_bytes: 6000,
        ..Limits::default()
    };
    assert!(matches!(
        unzip::extract(&root, &p("big.zip"), &RelPath::default(), limits),
        Err(FileError::ArchiveTooLarge)
    ));
    assert!(!d.root.join("a").exists());

    // Entry count limit.
    let names: Vec<String> = (0..20).map(|i| format!("f{i}")).collect();
    let items: Vec<Item<'_>> = names.iter().map(|n| Item::File(n, b"x")).collect();
    write_zip(&d, "many.zip", &items);
    let limits = Limits {
        max_entries: 10,
        ..Limits::default()
    };
    assert!(matches!(
        unzip::extract(&root, &p("many.zip"), &RelPath::default(), limits),
        Err(FileError::ArchiveRefused(_))
    ));
    assert!(!d.root.join("f0").exists());
}

#[test]
fn invalid_archives_are_refused() {
    let d = dirs();
    let root = open(&d);
    std::fs::write(d.root.join("fake.zip"), "not a zip").expect("write");
    assert!(matches!(
        extract(&root, "fake.zip"),
        Err(FileError::ArchiveRefused(_))
    ));
    symlink(d.outside.join("secret.txt"), d.root.join("link.zip")).expect("symlink");
    assert!(matches!(
        extract(&root, "link.zip"),
        Err(FileError::Symlink)
    ));
}
