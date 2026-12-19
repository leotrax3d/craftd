//! Retention: which old scheduled backups to delete.
//!
//! Only **scheduled** backups are ever deleted automatically: a manual
//! backup is a deliberate act (before an update, say) and stays until a
//! user deletes it. Manual backups do not count toward the limit either.

use crate::db::backups::{BackupKind, BackupRow, BackupStatus};

/// IDs of scheduled backups beyond the newest `keep`. Failed backups that
/// are newer than the oldest kept one stay (so a failure is visible for a
/// while); older ones go. Running backups are never selected.
pub fn select_for_deletion(backups: &[BackupRow], schedule_id: i64, keep: usize) -> Vec<String> {
    let mut scheduled: Vec<&BackupRow> = backups
        .iter()
        .filter(|b| {
            b.kind == BackupKind::Scheduled
                && b.schedule_id == Some(schedule_id)
                && b.status != BackupStatus::Running
        })
        .collect();
    scheduled.sort_by(|a, b| (b.created_at, &b.id).cmp(&(a.created_at, &a.id)));
    let mut kept = 0;
    let mut doomed = Vec::new();
    for b in scheduled {
        if kept < keep {
            if b.status == BackupStatus::Complete {
                kept += 1;
            }
        } else {
            doomed.push(b.id.clone());
        }
    }
    doomed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, kind: BackupKind, status: BackupStatus, created_at: i64) -> BackupRow {
        BackupRow {
            id: id.to_string(),
            server_id: "s".to_string(),
            kind,
            schedule_id: (kind == BackupKind::Scheduled).then_some(1),
            status,
            path: String::new(),
            size_bytes: 0,
            raw_bytes: 0,
            error: None,
            created_by: None,
            created_at,
            finished_at: None,
        }
    }

    use BackupKind::{Manual, Scheduled};
    use BackupStatus::{Complete, Failed, Running};

    #[test]
    fn keeps_the_newest_scheduled_backups() {
        let rows: Vec<_> = (1..=5)
            .map(|i| row(&format!("s{i}"), Scheduled, Complete, i))
            .collect();
        assert_eq!(select_for_deletion(&rows, 1, 3), ["s2", "s1"]);
        assert!(select_for_deletion(&rows, 1, 5).is_empty());
        assert!(select_for_deletion(&rows, 1, 9).is_empty());
        assert_eq!(select_for_deletion(&rows, 1, 1), ["s4", "s3", "s2", "s1"]);
    }

    #[test]
    fn manual_and_running_backups_are_never_selected_or_counted() {
        let mut rows = vec![
            row("m1", Manual, Complete, 1),
            row("m2", Manual, Complete, 2),
            row("r", Scheduled, Running, 3),
            row("s1", Scheduled, Complete, 4),
            row("s2", Scheduled, Complete, 5),
        ];
        let mut unrelated = row("other", Scheduled, Complete, 9);
        unrelated.schedule_id = Some(2);
        rows.push(unrelated);
        assert_eq!(select_for_deletion(&rows, 1, 1), ["s1"]);
        assert!(select_for_deletion(&rows, 1, 2).is_empty());
    }

    #[test]
    fn failed_backups_do_not_use_up_the_limit() {
        let rows = vec![
            row("s1", Scheduled, Complete, 1),
            row("s2", Scheduled, Complete, 2),
            row("f3", Scheduled, Failed, 3),
            row("s4", Scheduled, Complete, 4),
            row("f0", Scheduled, Failed, 0),
        ];
        // keep 2: s4 and s2 (f3 sits between them and stays), s1 and f0 go.
        assert_eq!(select_for_deletion(&rows, 1, 2), ["s1", "f0"]);
    }

    #[test]
    fn equal_timestamps_are_ordered_by_id() {
        let rows = vec![
            row("a", Scheduled, Complete, 7),
            row("b", Scheduled, Complete, 7),
        ];
        assert_eq!(select_for_deletion(&rows, 1, 1), ["a"]);
    }
}
