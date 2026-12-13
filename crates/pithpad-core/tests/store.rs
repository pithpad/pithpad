use pithpad_core::{Error, NoteUpdate, Store, MARK_END, MARK_START};

fn tags(t: &[&str]) -> Vec<String> {
    t.iter().map(|s| s.to_string()).collect()
}

fn seeded() -> Store {
    let mut s = Store::open_in_memory().unwrap();
    s.create_note(
        "Offline sync kickoff",
        "Notes stay in one local SQLite file.\nConflicts: last write wins per note for v1.",
        &tags(&["#Meeting", "rust"]),
    )
    .unwrap();
    s.create_note(
        "candle vs llama.cpp",
        "Qwen 0.5B gave usable speed on the ThinkPad. Synchronisation not covered.",
        &tags(&["rust"]),
    )
    .unwrap();
    s.create_note("Groceries", "eggs, coffee, oat milk", &[])
        .unwrap();
    s
}

#[test]
fn create_and_get_roundtrip() {
    let mut s = Store::open_in_memory().unwrap();
    let n = s
        .create_note("Title", "Body", &tags(&["B", "#a", "b"]))
        .unwrap();
    assert_eq!(n.title, "Title");
    assert_eq!(n.tags, vec!["a", "b"]);
    assert!(!n.pinned);
    assert_eq!(n.created_at, n.updated_at);
    assert_eq!(s.get_note(n.id).unwrap(), n);
}

#[test]
fn missing_note_is_not_found() {
    let mut s = Store::open_in_memory().unwrap();
    assert!(matches!(s.get_note(42), Err(Error::NotFound(42))));
    assert!(matches!(s.delete_note(42), Err(Error::NotFound(42))));
    assert!(matches!(
        s.update_note(42, NoteUpdate::default()),
        Err(Error::NotFound(42))
    ));
}

#[test]
fn update_changes_only_given_fields_and_bumps_time() {
    let mut s = seeded();
    let before = s.get_note(1).unwrap();
    let after = s
        .update_note(
            1,
            NoteUpdate {
                body: Some("new body".into()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(after.title, before.title);
    assert_eq!(after.body, "new body");
    assert_eq!(after.tags, before.tags);
    assert!(after.updated_at > before.updated_at);
}

#[test]
fn noop_update_keeps_timestamp() {
    let mut s = seeded();
    let before = s.get_note(1).unwrap();
    let after = s
        .update_note(
            1,
            NoteUpdate {
                title: Some(before.title.clone()),
                tags: Some(tags(&["rust", "meeting"])), // same set, other order
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(after, before);
}

#[test]
fn pinning_moves_note_to_top_without_editing_it() {
    let mut s = seeded();
    let groceries = s.list_notes(None).unwrap()[0].clone();
    assert_eq!(groceries.title, "Groceries"); // newest first
    let kickoff = s.get_note(1).unwrap();
    let pinned = s
        .update_note(
            1,
            NoteUpdate {
                pinned: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(pinned.pinned);
    assert_eq!(pinned.updated_at, kickoff.updated_at);
    assert_eq!(s.list_notes(None).unwrap()[0].id, 1);
}

#[test]
fn list_filters_by_tag() {
    let s = seeded();
    let rust: Vec<_> = s
        .list_notes(Some("#Rust"))
        .unwrap()
        .into_iter()
        .map(|n| n.id)
        .collect();
    assert_eq!(rust.len(), 2);
    assert!(s.list_notes(Some("nope")).unwrap().is_empty());
    assert_eq!(s.list_notes(None).unwrap().len(), 3);
}

#[test]
fn search_finds_body_and_marks_terms() {
    let s = seeded();
    let hits = s.search("last write", None, 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].note.id, 1);
    let marked = format!("{MARK_START}last{MARK_END} {MARK_START}write{MARK_END}");
    assert!(
        hits[0].snippet.contains(&marked),
        "snippet: {}",
        hits[0].snippet
    );
}

#[test]
fn search_prefix_matches_while_typing() {
    let s = seeded();
    let ids: Vec<_> = s
        .search("synchro", None, 10)
        .unwrap()
        .iter()
        .map(|h| h.note.id)
        .collect();
    assert_eq!(ids, vec![2]);
}

#[test]
fn title_match_ranks_above_body_match() {
    let mut s = seeded();
    s.create_note("Speed notes", "nothing else", &[]).unwrap();
    let hits = s.search("speed", None, 10).unwrap();
    assert_eq!(hits[0].note.title, "Speed notes");
    assert!(hits[0].title_marked.contains(MARK_START));
    assert!(hits[0].score > hits[1].score);
}

#[test]
fn search_respects_tag_and_survives_syntax() {
    let s = seeded();
    assert!(s.search("eggs", Some("rust"), 10).unwrap().is_empty());
    assert_eq!(s.search("eggs", None, 10).unwrap().len(), 1);
    assert!(s.search("\"unbalanced AND (", None, 10).is_ok());
    assert!(s.search("   ", None, 10).unwrap().is_empty());
}

#[test]
fn search_index_follows_edits_and_deletes() {
    let mut s = seeded();
    s.update_note(
        3,
        NoteUpdate {
            body: Some("bread and butter".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(s.search("coffee", None, 10).unwrap().is_empty());
    assert_eq!(s.search("butter", None, 10).unwrap().len(), 1);
    s.delete_note(3).unwrap();
    assert!(s.search("butter", None, 10).unwrap().is_empty());
    assert_eq!(s.count_notes().unwrap(), 2);
}

#[test]
fn tags_are_counted_and_removed_with_notes() {
    let mut s = seeded();
    let t = s.list_tags().unwrap();
    assert_eq!((t[0].tag.as_str(), t[0].count), ("rust", 2));
    assert_eq!((t[1].tag.as_str(), t[1].count), ("meeting", 1));
    s.delete_note(1).unwrap();
    let t = s.list_tags().unwrap();
    assert_eq!(t.len(), 1);
    assert_eq!(t[0].count, 1);
}

#[test]
fn preview_is_one_line_without_markdown() {
    let mut s = Store::open_in_memory().unwrap();
    s.create_note("x", "# Heading\n\n- first item\n- second", &[])
        .unwrap();
    assert_eq!(
        s.list_notes(None).unwrap()[0].preview,
        "Heading first item second"
    );
}

#[test]
fn reopening_a_file_keeps_notes_and_schema() {
    let dir = std::env::temp_dir().join(format!("pithpad-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("notes.db");
    {
        let mut s = Store::open(&path).unwrap();
        s.create_note("kept", "across restarts", &[]).unwrap();
    }
    let s = Store::open(&path).unwrap();
    assert_eq!(s.search("restarts", None, 5).unwrap().len(), 1);
    drop(s); // Windows can't delete an open database
    std::fs::remove_dir_all(&dir).unwrap();
}
