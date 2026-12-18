//! Size of a server directory.

use std::path::Path;

/// Most directory entries visited, so a huge or hostile tree cannot keep
/// the thread busy; the size is then a lower bound.
const MAX_ENTRIES: usize = 2_000_000;

/// Total size in bytes of the files below `root`. Symlinks are not followed
/// (and not counted); unreadable entries are skipped.
pub fn dir_size(root: &Path) -> u64 {
    let mut total = 0u64;
    let mut visited = 0usize;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            visited += 1;
            if visited > MAX_ENTRIES {
                return total;
            }
            // `DirEntry::metadata` does not follow symlinks.
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                stack.push(entry.path());
            } else if meta.is_file() {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}
