//! The trash and note history.
use pithpad_core::{ChunkVector, Error, NoteUpdate, SearchMode, Store, TRASH_DAYS, VERSION_LIMIT};

const MODEL: &str = "test-model";
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

fn tags(t: &[&str]) -> Vec<String> {
    t.iter().map(|s| s.to_string()).collect()
}

fn seeded() -> Store {
    let mut s = Store::open_in_memory().unwrap();
    s.create_note(
        "Sync kickoff",
        "Conflicts: last write wins.",
        &tags(&["meeting"]),
    )
    .unwrap();
    s.create_note("Groceries", "eggs, coffee, bread", &tags(&["home"]))
        .unwrap();
    s
}

fn index_all(s: &mut Store) {
    loop {
        let jobs = s.next_to_embed(MODEL, 8).unwrap();
        if jobs.is_empty() {
            break;
        }
        for job in jobs {
            let chunk = ChunkVector {
                start: 0,
                end: job.text.len(),
                vector: vec![1.0, 0.0],
            };
            assert!(s.save_embedding(MODEL, &job, &[chunk]).unwrap());
        }
    }
}

fn body(text: &str) -> NoteUpdate {
    NoteUpdate {
        body: Some(text.into()),
        ..Default::default()
    }
}

#[test]
fn trashed_notes_leave_lists_tags_search_and_meaning() {
    let mut s = seeded();
    index_all(&mut s);
    let groceries = s.list_notes(None).unwrap()[0].id;
    s.trash_note(groceries).unwrap();

    assert_eq!(s.list_notes(None).unwrap().len(), 1);
    assert_eq!(s.count_notes().unwrap(), 1);
    assert!(s.list_tags().unwrap().iter().all(|t| t.tag != "home"));
    assert!(s.search("coffee", None, 10).unwrap().is_empty());
    let meaning = s
        .hybrid_search("x", Some(&[1.0, 0.0]), MODEL, SearchMode::Meaning, None, 10)
        .unwrap();
    assert!(meaning.iter().all(|h| h.note.id != groceries));
    assert_eq!(s.index_status(MODEL).unwrap().total, 1);
    assert!(s.next_to_embed(MODEL, 8).unwrap().is_empty());

    // Still readable, but not editable.
    let n = s.get_note(groceries).unwrap();
    assert!(n.deleted_at.is_some());
    assert!(matches!(
        s.update_note(groceries, body("tea")),
        Err(Error::InTrash(_))
    ));
    assert!(matches!(s.trash_note(groceries), Err(Error::NotFound(_))));

    let trash = s.list_trash().unwrap();
    assert_eq!(trash.len(), 1);
    assert_eq!(trash[0].note.title, "Groceries");
    assert_eq!(trash[0].purge_at - trash[0].deleted_at, TRASH_DAYS * DAY_MS);
    assert_eq!(s.count_trash().unwrap(), 1);
}

#[test]
fn restore_brings_it_back_and_it_is_indexed_again() {
    let mut s = seeded();
    index_all(&mut s);
    let id = s.list_notes(None).unwrap()[0].id;
    s.trash_note(id).unwrap();
    let n = s.restore_note(id).unwrap();
    assert_eq!(n.deleted_at, None);
    assert_eq!(s.list_notes(None).unwrap().len(), 2);
    assert_eq!(s.search("coffee", None, 10).unwrap().len(), 1);
    // Its vectors went with the trash; the indexer picks it up again.
    let pending = s.next_to_embed(MODEL, 8).unwrap();
    assert_eq!(pending.iter().map(|p| p.id).collect::<Vec<_>>(), vec![id]);
    assert!(matches!(s.restore_note(id), Err(Error::NotFound(_))));
}

#[test]
fn delete_forever_only_from_the_trash() {
    let mut s = seeded();
    let ids: Vec<i64> = s.list_notes(None).unwrap().iter().map(|n| n.id).collect();
    assert!(matches!(s.delete_forever(ids[0]), Err(Error::NotFound(_))));
    s.trash_note(ids[0]).unwrap();
    s.save_version(ids[0], "ai").unwrap_err(); // trashed notes can't change
    s.delete_forever(ids[0]).unwrap();
    assert!(matches!(s.get_note(ids[0]), Err(Error::NotFound(_))));
    assert!(s.list_trash().unwrap().is_empty());

    s.trash_note(ids[1]).unwrap();
    assert_eq!(s.empty_trash().unwrap(), 1);
    assert_eq!(s.count_notes().unwrap(), 0);
}

#[test]
fn old_trash_is_purged() {
    let mut s = seeded();
    let id = s.list_notes(None).unwrap()[0].id;
    s.trash_note(id).unwrap();
    let now = s.list_trash().unwrap()[0].deleted_at;
    assert_eq!(s.purge_trash(now + (TRASH_DAYS - 1) * DAY_MS).unwrap(), 0);
    assert_eq!(s.purge_trash(now + TRASH_DAYS * DAY_MS).unwrap(), 1);
    assert!(s.list_trash().unwrap().is_empty());
}

#[test]
fn an_edit_keeps_the_note_as_it_was_once_per_gap() {
    let mut s = seeded();
    let id = s.list_notes(None).unwrap()[1].id;
    assert!(s.list_versions(id).unwrap().is_empty());
    s.update_note(id, body("Conflicts: last write wins. Both copies kept."))
        .unwrap();
    s.update_note(
        id,
        body("Conflicts: last write wins. Both copies are kept."),
    )
    .unwrap();
    // Pinning and no-op saves are not edits.
    s.update_note(
        id,
        NoteUpdate {
            pinned: Some(true),
            ..Default::default()
        },
    )
    .unwrap();
    let versions = s.list_versions(id).unwrap();
    assert_eq!(versions.len(), 1, "one version per editing session");
    let v = s.get_version(versions[0].id).unwrap();
    assert_eq!(v.body, "Conflicts: last write wins.");
    assert_eq!(v.tags, tags(&["meeting"]));
    assert_eq!(v.reason, "edit");
    assert_eq!(versions[0].words, 4);
}

#[test]
fn ai_and_restore_versions_are_always_kept_and_restore_can_be_undone() {
    let mut s = seeded();
    let id = s.list_notes(None).unwrap()[1].id;
    s.update_note(id, body("second")).unwrap(); // keeps "Conflicts…"
    s.save_version(id, "ai").unwrap(); // keeps "second"
    s.save_version(id, "ai").unwrap(); // same text: not kept twice
    s.update_note(id, body("third")).unwrap();

    let versions = s.list_versions(id).unwrap();
    assert_eq!(
        versions
            .iter()
            .map(|v| v.reason.as_str())
            .collect::<Vec<_>>(),
        vec!["ai", "edit"]
    );
    let first = versions[1].id;
    let n = s.restore_version(first).unwrap();
    assert_eq!(n.body, "Conflicts: last write wins.");
    // "third" was kept before the restore, so it can be put back.
    let versions = s.list_versions(id).unwrap();
    assert_eq!(versions[0].reason, "restore");
    assert_eq!(s.get_version(versions[0].id).unwrap().body, "third");
    assert!(matches!(
        s.get_version(9999),
        Err(Error::VersionNotFound(_))
    ));
}

#[test]
fn versions_are_capped_and_go_with_the_note() {
    let mut s = seeded();
    let id = s.list_notes(None).unwrap()[1].id;
    for i in 0..VERSION_LIMIT + 5 {
        s.update_note(id, body(&format!("draft {i}"))).unwrap();
        s.save_version(id, "ai").unwrap();
    }
    let versions = s.list_versions(id).unwrap();
    assert_eq!(versions.len() as i64, VERSION_LIMIT);
    let newest = s.get_version(versions[0].id).unwrap();
    assert_eq!(newest.body, format!("draft {}", VERSION_LIMIT + 4));

    s.trash_note(id).unwrap();
    s.delete_forever(id).unwrap();
    assert!(s.list_versions(id).unwrap().is_empty());
}

#[test]
fn an_old_database_gains_trash_and_history() {
    let dir = std::env::temp_dir().join(format!("pithpad-mig-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("notes.db");
    let _ = std::fs::remove_file(&path);
    {
        // A version-2 file, as 0.3.x wrote it.
        let s = Store::open(&path).unwrap();
        drop(s);
        let c = rusqlite::Connection::open(&path).unwrap();
        c.execute_batch(
            "DROP TABLE note_versions; DROP INDEX notes_deleted;
             ALTER TABLE notes DROP COLUMN deleted_at; PRAGMA user_version = 2;
             INSERT INTO notes (title, body, created_at, updated_at) VALUES ('Old', 'kept', 1, 1);",
        )
        .unwrap();
    }
    let mut s = Store::open(&path).unwrap();
    let n = &s.list_notes(None).unwrap()[0];
    assert_eq!((n.title.as_str(), n.preview.as_str()), ("Old", "kept"));
    s.trash_note(n.id).unwrap();
    assert_eq!(s.list_trash().unwrap().len(), 1);
    drop(s); // Windows can't delete an open database
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn referenced_images_cover_trash_and_versions() {
    let name = |c: &str| format!("{}.png", c.repeat(64));
    let mut s = Store::open_in_memory().unwrap();
    let live = s
        .create_note("a", &format!("![](images/{})", name("a")), &[])
        .unwrap();
    let trashed = s
        .create_note("b", &format!("![](images/{})", name("b")), &[])
        .unwrap();
    s.trash_note(trashed.id).unwrap();
    s.save_version(live.id, "test").unwrap();
    s.update_note(
        live.id,
        NoteUpdate {
            body: Some("no images now".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let used = s.referenced_images().unwrap();
    assert!(used.contains(&name("a")), "kept by the saved version");
    assert!(used.contains(&name("b")), "kept by the note in the trash");
    assert_eq!(used.len(), 2);
}
