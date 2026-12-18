//! Archive roundtrip, hostile archives, directory rules and the
//! `save-on` guarantee of a failed backup.

use std::{
    collections::BTreeMap,
    os::unix::{fs::symlink, fs::PermissionsExt},
    path::{Path, PathBuf},
    sync::{atomic::Ordering, Arc},
};

use tar::{EntryType, Header};

use super::{
    archive::{self, ExtractLimits},
    job::archive_quiesced,
    quiesce::fake::FakeRcon,
    BackupError, Phase, Progress,
};

/// A fresh temp directory, removed on drop.
struct Tmp(PathBuf);

impl Tmp {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "craftd-backup-test-{}",
            crate::auth::random_hex(8).expect("rnd")
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        Self(dir)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Relative path to `(kind, content)` of everything below `root`.
fn tree(root: &Path) -> BTreeMap<String, String> {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
        for entry in std::fs::read_dir(dir).expect("read_dir") {
            let entry = entry.expect("entry");
            let path = entry.path();
            let rel = path.strip_prefix(base).expect("prefix").to_string_lossy();
            let meta = std::fs::symlink_metadata(&path).expect("lstat");
            if meta.is_dir() {
                out.insert(format!("{rel}/"), String::new());
                walk(base, &path, out);
            } else if meta.is_file() {
                out.insert(
                    rel.to_string(),
                    String::from_utf8_lossy(&std::fs::read(&path).expect("read")).into_owned(),
                );
            } else {
                out.insert(rel.to_string(), "<special>".to_string());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn sample_server(dir: &Path) {
    std::fs::create_dir_all(dir.join("world/region")).expect("mkdir");
    std::fs::create_dir_all(dir.join("plugins/empty")).expect("mkdir");
    std::fs::write(dir.join("server.properties"), "motd=hello\n").expect("write");
    std::fs::write(dir.join("world/level.dat"), "level").expect("write");
    // Bigger than the copy buffers, with a recognizable pattern.
    let big: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(dir.join("world/region/r.0.0.mca"), &big).expect("write");
    std::fs::write(dir.join("start.sh"), "#!/bin/sh\n").expect("write");
    std::fs::set_permissions(dir.join("start.sh"), std::fs::Permissions::from_mode(0o755))
        .expect("chmod");
    std::fs::write(dir.join("ünïcode name.txt"), "unicode").expect("write");
}

#[test]
fn archive_roundtrip_restores_the_tree() {
    let tmp = Tmp::new();
    let server = tmp.path("server");
    sample_server(&server);
    let archive_path = tmp.path("backup.tar.zst");

    let progress = Progress::default();
    let (stats, size) = archive::create(&server, &archive_path, &progress, &[]).expect("create");
    assert_eq!(stats.files, 5);
    assert_eq!(stats.skipped, 0);
    assert!(stats.dirs >= 4);
    assert_eq!(stats.bytes, 11 + 5 + 3_000_000 + 10 + 7);
    assert!(size > 0 && size < stats.bytes, "compressed: {size}");
    assert_eq!(progress.done.load(Ordering::Relaxed), stats.bytes);
    assert_eq!(progress.total.load(Ordering::Relaxed), stats.bytes);
    // Never left half-written.
    assert!(!tmp.path("backup.tar.zst.partial").exists());
    // Backups can hold secrets.
    let mode = std::fs::metadata(&archive_path)
        .expect("meta")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);

    let restored = tmp.path("restored");
    let progress = Progress::default();
    let out = archive::extract(
        &archive_path,
        &restored,
        &server,
        &progress,
        ExtractLimits::default(),
    )
    .expect("extract");
    assert_eq!(out.files, stats.files);
    assert_eq!(progress.done.load(Ordering::Relaxed), stats.bytes);
    assert_eq!(tree(&restored), tree(&server));
    // Executable bit survives; others are plain files.
    let mode = |p: &str| {
        std::fs::metadata(restored.join(p))
            .expect("meta")
            .permissions()
            .mode()
            & 0o777
    };
    assert_eq!(mode("start.sh"), 0o755);
    assert_eq!(mode("server.properties"), 0o644);
}

#[test]
fn archive_skips_links_special_files_and_transient_names() {
    let tmp = Tmp::new();
    let server = tmp.path("server");
    sample_server(&server);
    let secret = tmp.path("secret.txt");
    std::fs::write(&secret, "do not archive").expect("write");
    symlink(&secret, server.join("link-to-file")).expect("symlink");
    symlink(tmp.path("nowhere"), server.join("dangling")).expect("symlink");
    symlink(&tmp.0, server.join("world/link-to-dir")).expect("symlink");
    // A FIFO must neither block the backup nor end up in it.
    rustix::fs::mknodat(
        rustix::fs::CWD,
        server.join("fifo"),
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
        0,
    )
    .expect("mkfifo");
    std::fs::write(server.join(".paused"), "").expect("write");
    std::fs::write(server.join(".craftd-abc.tmp"), "tmp").expect("write");
    std::fs::write(server.join("world/.paused"), "kept: not at the root").expect("write");

    let archive_path = tmp.path("backup.tar.zst");
    let (stats, _) =
        archive::create(&server, &archive_path, &Progress::default(), &[]).expect("create");
    assert_eq!(stats.skipped, 4, "3 links and the FIFO");

    let restored = tmp.path("restored");
    archive::extract(
        &archive_path,
        &restored,
        &server,
        &Progress::default(),
        ExtractLimits::default(),
    )
    .expect("extract");
    let files = tree(&restored);
    for gone in [
        "link-to-file",
        "dangling",
        "world/link-to-dir",
        "fifo",
        ".paused",
        ".craftd-abc.tmp",
    ] {
        assert!(!files.contains_key(gone), "{gone} was archived");
    }
    assert!(files.contains_key("world/.paused"));
    assert!(!files.values().any(|c| c.contains("do not archive")));
}

#[test]
fn a_file_that_shrinks_while_read_keeps_the_archive_valid() {
    // The reader pads with zeros up to the size announced in the header.
    let tmp = Tmp::new();
    let file = tmp.path("short.bin");
    std::fs::write(&file, b"abc").expect("write");
    let progress = Progress::default();
    let mut reader = super::archive::tests_exact_reader(
        std::fs::File::open(&file).expect("open"),
        10,
        &progress,
    );
    let mut out = Vec::new();
    std::io::Read::read_to_end(&mut reader, &mut out).expect("read");
    assert_eq!(out, b"abc\0\0\0\0\0\0\0");
    assert_eq!(progress.done.load(Ordering::Relaxed), 10);
}

// --- Hostile archives -----------------------------------------------------------

/// One entry of a hand-made archive. The name is written into the header
/// verbatim (the `tar` crate would refuse `..`).
struct Raw<'a> {
    name: &'a [u8],
    kind: EntryType,
    data: &'a [u8],
    link: &'a [u8],
}

fn file<'a>(name: &'a [u8], data: &'a [u8]) -> Raw<'a> {
    Raw {
        name,
        kind: EntryType::Regular,
        data,
        link: b"",
    }
}

fn make_archive(entries: &[Raw<'_>]) -> Vec<u8> {
    let mut builder = tar::Builder::new(Vec::new());
    for e in entries {
        let mut h = Header::new_gnu();
        h.set_entry_type(e.kind);
        h.set_size(e.data.len() as u64);
        h.set_mode(0o644);
        {
            let old = h.as_old_mut();
            old.name[..e.name.len()].copy_from_slice(e.name);
            old.linkname[..e.link.len()].copy_from_slice(e.link);
        }
        h.set_cksum();
        builder.append(&h, e.data).expect("append");
    }
    let tar = builder.into_inner().expect("tar");
    zstd::encode_all(&tar[..], 3).expect("zstd")
}

/// Extracts `entries` next to a sentinel and returns the result. Asserts
/// that nothing outside the destination changed.
fn try_extract(entries: &[Raw<'_>], limits: ExtractLimits) -> Result<(), BackupError> {
    let tmp = Tmp::new();
    // `outside` is where `..` or absolute paths would land.
    let outside = tmp.path("outside");
    std::fs::create_dir_all(&outside).expect("mkdir");
    std::fs::write(outside.join("sentinel"), "keep").expect("write");
    let area = tmp.path("area");
    std::fs::create_dir_all(&area).expect("mkdir");
    let live = area.join("live");
    std::fs::create_dir_all(&live).expect("mkdir");
    let archive_path = tmp.path("evil.tar.zst");
    std::fs::write(&archive_path, make_archive(entries)).expect("write");
    let before = tree(&tmp.0);

    let dest = area.join("dest");
    let result = archive::extract(&archive_path, &dest, &live, &Progress::default(), limits);
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&dest);
        assert_eq!(
            tree(&tmp.0),
            before,
            "nothing may change outside the restore"
        );
    }
    // In any case nothing was written next to the destination.
    assert_eq!(
        tree(&outside),
        BTreeMap::from([("sentinel".into(), "keep".into())])
    );
    assert!(!area.join("escape.txt").exists());
    assert!(!tmp.path("escape.txt").exists());
    result.map(|_| ())
}

fn refused(entries: &[Raw<'_>]) {
    match try_extract(entries, ExtractLimits::default()) {
        Err(BackupError::ArchiveRefused(_)) => {}
        other => panic!("expected the archive to be refused, got {other:?}"),
    }
}

#[test]
fn restore_refuses_path_traversal_and_absolute_names() {
    for name in [
        &b"../escape.txt"[..],
        b"../../escape.txt",
        b"a/../../escape.txt",
        b"a/../escape.txt",
        b"/etc/escape.txt",
        b"/escape.txt",
        b"./escape.txt",
        b"a/./b",
        b"a//b",
        b"a\\..\\escape.txt",
        b"..",
        b".",
        b"/",
        b"a/b\x01c",
        b"\xff\xfe",
    ] {
        refused(&[file(b"ok.txt", b"fine"), file(name, b"evil")]);
    }
}

#[test]
fn restore_refuses_links_and_special_files() {
    for kind in [
        EntryType::Symlink,
        EntryType::Link,
        EntryType::Char,
        EntryType::Block,
        EntryType::Fifo,
        EntryType::GNUSparse,
    ] {
        refused(&[Raw {
            name: b"thing",
            kind,
            data: b"",
            link: b"/etc/passwd",
        }]);
    }
    // A link to the outside, then a file written "through" it.
    refused(&[
        Raw {
            name: b"link",
            kind: EntryType::Symlink,
            data: b"",
            link: b"../outside",
        },
        file(b"link/escape.txt", b"evil"),
    ]);
    // A hard link to something outside, then a write to it.
    refused(&[
        Raw {
            name: b"hard",
            kind: EntryType::Link,
            data: b"",
            link: b"../outside/sentinel",
        },
        file(b"hard", b"overwritten"),
    ]);
}

#[test]
fn restore_refuses_conflicting_entries() {
    // Same file twice: the second must not replace the first silently.
    refused(&[file(b"a.txt", b"one"), file(b"a.txt", b"two")]);
    // A directory below a file.
    refused(&[file(b"a", b"file"), file(b"a/b.txt", b"x")]);
}

#[test]
fn restore_enforces_limits_and_rejects_damaged_archives() {
    let entries = [file(b"1", b"a"), file(b"2", b"b"), file(b"3", b"c")];
    let limits = ExtractLimits {
        max_entries: 2,
        ..ExtractLimits::default()
    };
    assert!(matches!(
        try_extract(&entries, limits),
        Err(BackupError::ArchiveRefused("too many entries"))
    ));
    let limits = ExtractLimits {
        max_total_bytes: 2,
        ..ExtractLimits::default()
    };
    assert!(matches!(
        try_extract(&entries, limits),
        Err(BackupError::ArchiveRefused("archive too large"))
    ));
    assert!(try_extract(&entries, ExtractLimits::default()).is_ok());

    // Not an archive at all, and a truncated one.
    let tmp = Tmp::new();
    let live = tmp.path("live");
    std::fs::create_dir_all(&live).expect("mkdir");
    let junk = tmp.path("junk.tar.zst");
    std::fs::write(&junk, b"definitely not zstd").expect("write");
    let r = archive::extract(
        &junk,
        &tmp.path("d1"),
        &live,
        &Progress::default(),
        ExtractLimits::default(),
    );
    assert!(matches!(r, Err(BackupError::ArchiveRefused(_))), "{r:?}");

    let full = make_archive(&[file(b"big.bin", &vec![7u8; 100_000])]);
    let cut = tmp.path("cut.tar.zst");
    std::fs::write(&cut, &full[..full.len() / 2]).expect("write");
    let r = archive::extract(
        &cut,
        &tmp.path("d2"),
        &live,
        &Progress::default(),
        ExtractLimits::default(),
    );
    assert!(matches!(r, Err(BackupError::ArchiveRefused(_))), "{r:?}");
}

#[test]
fn restore_refuses_an_archive_that_is_a_symlink() {
    let tmp = Tmp::new();
    let live = tmp.path("live");
    std::fs::create_dir_all(&live).expect("mkdir");
    let real = tmp.path("real.tar.zst");
    std::fs::write(&real, make_archive(&[file(b"a", b"b")])).expect("write");
    let link = tmp.path("link.tar.zst");
    symlink(&real, &link).expect("symlink");
    let r = archive::extract(
        &link,
        &tmp.path("d"),
        &live,
        &Progress::default(),
        ExtractLimits::default(),
    );
    assert!(r.is_err(), "{r:?}");
}

// --- Swap ----------------------------------------------------------------------

#[test]
fn swap_replaces_the_directory_and_keeps_the_old_data() {
    let tmp = Tmp::new();
    let (live, fresh, previous) = (tmp.path("live"), tmp.path("fresh"), tmp.path("previous"));
    for (dir, content) in [(&live, "old"), (&fresh, "new")] {
        std::fs::create_dir_all(dir).expect("mkdir");
        std::fs::write(dir.join("data"), content).expect("write");
    }
    let old = archive::swap(&live, &fresh, &previous)
        .expect("swap")
        .expect("old data");
    assert_eq!(old, previous);
    assert_eq!(
        std::fs::read_to_string(live.join("data")).expect("read"),
        "new"
    );
    assert_eq!(
        std::fs::read_to_string(previous.join("data")).expect("read"),
        "old"
    );
    assert!(!fresh.exists());
}

#[test]
fn swap_without_a_live_directory_just_moves_the_new_one_in() {
    let tmp = Tmp::new();
    let (live, fresh, previous) = (tmp.path("live"), tmp.path("fresh"), tmp.path("previous"));
    std::fs::create_dir_all(&fresh).expect("mkdir");
    std::fs::write(fresh.join("data"), "new").expect("write");
    assert_eq!(archive::swap(&live, &fresh, &previous).expect("swap"), None);
    assert_eq!(
        std::fs::read_to_string(live.join("data")).expect("read"),
        "new"
    );
}

// --- Failed backups still send save-on --------------------------------------------

#[tokio::test]
async fn failed_archive_still_sends_save_on() {
    let tmp = Tmp::new();
    let server = tmp.path("server");
    sample_server(&server);
    // The destination folder does not exist: creating the archive fails.
    let dest = tmp.path("missing-dir/backup.tar.zst");
    let mut rcon = FakeRcon::default();
    let result = archive_quiesced(
        Some(&mut rcon),
        server,
        dest,
        Arc::new(Progress::default()),
        vec![],
    )
    .await;
    assert!(matches!(result, Err(BackupError::Io(_))), "{result:?}");
    assert_eq!(rcon.log(), ["save-off", "save-all flush", "save-on"]);
}

#[tokio::test]
async fn successful_archive_is_framed_by_save_off_and_save_on() {
    let tmp = Tmp::new();
    let server = tmp.path("server");
    sample_server(&server);
    let dest = tmp.path("backup.tar.zst");
    let progress = Arc::new(Progress::default());
    let mut rcon = FakeRcon::default();
    let (stats, _, autosave) = archive_quiesced(
        Some(&mut rcon),
        server,
        dest.clone(),
        progress.clone(),
        vec![],
    )
    .await
    .expect("backup");
    assert!(autosave);
    assert_eq!(stats.files, 5);
    assert!(dest.is_file());
    assert_eq!(progress.phase(), Phase::Archiving);
    assert_eq!(rcon.log(), ["save-off", "save-all flush", "save-on"]);
}

#[tokio::test]
async fn failed_flush_does_not_archive_but_sends_save_on() {
    let tmp = Tmp::new();
    let server = tmp.path("server");
    sample_server(&server);
    let dest = tmp.path("backup.tar.zst");
    let mut rcon = FakeRcon::failing(&["save-all flush"]);
    let result = archive_quiesced(
        Some(&mut rcon),
        server,
        dest.clone(),
        Arc::new(Progress::default()),
        vec![],
    )
    .await;
    assert!(matches!(result, Err(BackupError::Rcon(_))));
    assert!(!dest.exists());
    assert_eq!(rcon.log(), ["save-off", "save-all flush", "save-on"]);
}

#[tokio::test]
async fn sleeping_and_stopped_servers_need_no_rcon() {
    let tmp = Tmp::new();
    let server = tmp.path("server");
    sample_server(&server);
    let dest = tmp.path("backup.tar.zst");
    let (stats, _, autosave) = archive_quiesced(None, server, dest.clone(), Arc::default(), vec![])
        .await
        .expect("backup");
    assert!(autosave);
    assert_eq!(stats.files, 5);
}

// --- Backup directory -------------------------------------------------------------

#[test]
fn backup_dir_rules() {
    use super::{validate_dir, DirError};
    let tmp = Tmp::new();
    let servers = tmp.path("data/servers");
    std::fs::create_dir_all(&servers).expect("mkdir");

    // Created if missing, canonical on return.
    let ok = validate_dir(&tmp.path("data/backups/deeper"), &servers).expect("valid");
    assert!(ok.is_dir());
    let mode = std::fs::metadata(&ok).expect("meta").permissions().mode();
    assert_eq!(mode & 0o777, 0o700);

    for bad in ["relative/dir", "/tmp/../etc", "/tmp/./x", "/tmp/a\nb"] {
        assert!(
            matches!(
                validate_dir(Path::new(bad), &servers),
                Err(DirError::NotAbsolute)
            ),
            "{bad}"
        );
    }
    // Inside the servers' data: the file manager would reach it.
    for inside in [
        servers.clone(),
        servers.join("some-id"),
        servers.join("a/b"),
    ] {
        assert!(
            matches!(
                validate_dir(&inside, &servers),
                Err(DirError::InsideServers)
            ),
            "{inside:?}"
        );
    }
    // A symlink into the servers' data is resolved first.
    let link = tmp.path("data/link");
    symlink(&servers, &link).expect("symlink");
    assert!(matches!(
        validate_dir(&link, &servers),
        Err(DirError::InsideServers)
    ));
    // Not writable.
    let file = tmp.path("a-file");
    std::fs::write(&file, "x").expect("write");
    assert!(matches!(
        validate_dir(&file.join("sub"), &servers),
        Err(DirError::NotWritable(_))
    ));
}

#[test]
fn archive_paths_are_checked_before_deleting() {
    use super::is_archive_path;
    assert!(is_archive_path(Path::new("/data/backups/s/abc.tar.zst")));
    for bad in [
        "relative/abc.tar.zst",
        "/data/backups/abc.tar",
        "/data/backups/.tar.zst.partial",
        "/etc/passwd",
        "/",
        "",
    ] {
        assert!(!is_archive_path(Path::new(bad)), "{bad}");
    }
}

#[test]
fn utc_stamp_format() {
    assert_eq!(super::utc_stamp(0), "19700101-000000");
    assert_eq!(super::utc_stamp(951_782_400 + 86_399), "20000229-235959");
    assert_eq!(super::utc_stamp(1_797_589_800), "20261218-103000");
}

#[test]
fn error_codes_are_stable() {
    assert_eq!(BackupError::Busy.code(), "backup_busy");
    assert_eq!(
        BackupError::Io(std::io::Error::from_raw_os_error(libc::ENOSPC)).code(),
        "disk_full"
    );
    assert_eq!(
        BackupError::Io(std::io::Error::other("x")).code(),
        "io_error"
    );
    assert_eq!(BackupError::ArchiveRefused("x").code(), "archive_refused");
}

#[test]
fn manager_allows_one_job_per_server_and_remembers_the_last() {
    use super::{BackupManager, JobKind};
    use uuid::Uuid;
    let manager = BackupManager::default();
    let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
    let first = Uuid::from_u128(10);
    manager
        .begin(a, JobKind::Backup, first, 100)
        .expect("begin");
    assert!(matches!(
        manager.begin(a, JobKind::Restore, Uuid::from_u128(11), 100),
        Err(BackupError::Busy)
    ));
    manager
        .begin(b, JobKind::Restore, Uuid::from_u128(12), 100)
        .expect("other server");
    assert!(manager.is_restoring(b));
    assert!(!manager.is_restoring(a));
    assert_eq!(manager.jobs().len(), 2);
    assert_eq!(manager.job(a).expect("job").phase, Phase::Queued);

    manager.end(a, false, Some("io_error"), 105);
    assert!(manager.job(a).is_none());
    let last = manager.last_finished(a).expect("last");
    assert!(!last.ok);
    assert_eq!(last.error.as_deref(), Some("io_error"));
    assert_eq!(last.backup_id, first.to_string());
    // A new job clears the old result.
    manager
        .begin(a, JobKind::Backup, Uuid::from_u128(13), 110)
        .expect("again");
    assert!(manager.last_finished(a).is_none());
}

#[test]
fn excluded_directory_and_file_are_omitted_from_archive_and_progress() {
    let tmp = Tmp::new();
    let source = tmp.path("server");
    std::fs::create_dir_all(source.join("logs/nested")).expect("logs");
    for name in ["logs/nested/latest.log", "debug.txt", "debug.txt.old"] {
        std::fs::write(source.join(name), b"data").expect("write fixture");
    }
    let archive_path = tmp.path("backup.tar.zst");
    let progress = Progress::default();
    let exclusions = ["logs".to_owned(), "debug.txt".to_owned()];
    let (stats, _) =
        archive::create(&source, &archive_path, &progress, &exclusions).expect("create archive");
    assert_eq!(stats.files, 1);
    assert_eq!(progress.total.load(Ordering::Relaxed), 4);
    let restored = tmp.path("restored");
    archive::extract(
        &archive_path,
        &restored,
        &source,
        &Progress::default(),
        ExtractLimits::default(),
    )
    .expect("restore archive");
    assert!(!restored.join("logs").exists());
    assert!(!restored.join("debug.txt").exists());
    assert!(restored.join("debug.txt.old").is_file());
}
