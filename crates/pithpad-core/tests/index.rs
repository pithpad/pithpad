//! Search-by-meaning storage and ranking, with small hand-made unit vectors
//! standing in for real embeddings.

use pithpad_core::{
    embedding_text, ChunkVector, MatchKind, NoteUpdate, SearchMode, Store, MIN_SIMILARITY,
};

const MODEL: &str = "test-model";

fn unit(v: [f32; 4]) -> Vec<f32> {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    v.iter().map(|x| x / n).collect()
}

/// A stand-in embedding model. Topic axes: x = hardware speed,
/// y = sync/storage, z = food, w = none of these.
fn topic(text: &str) -> Vec<f32> {
    let t = text.to_lowercase();
    let has = |w: &[&str]| w.iter().any(|x| t.contains(x)) as u8 as f32;
    let x = has(&["fast", "thinkpad", "laptop", "tokens"]);
    let y = has(&["sync", "sqlite", "conflict"]);
    let z = has(&["eggs", "coffee", "bread"]);
    unit([x, y, z, if x + y + z == 0.0 { 1.0 } else { 0.0 }])
}

/// Indexes every pending note with `topic` as the "model".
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
                vector: topic(&job.text),
            };
            assert!(s.save_embedding(MODEL, &job, &[chunk]).unwrap());
        }
    }
}

fn seeded() -> Store {
    let mut s = Store::open_in_memory().unwrap();
    s.create_note(
        "Offline sync kickoff",
        "Conflicts: last write wins. SQLite file.",
        &["meeting".into()],
    )
    .unwrap();
    s.create_note(
        "Benchmarks",
        "Qwen gave usable speed on the ThinkPad.",
        &["rust".into()],
    )
    .unwrap();
    s.create_note("Groceries", "eggs, coffee, bread", &[])
        .unwrap();
    s
}

fn titles(hits: &[pithpad_core::SearchHit]) -> Vec<&str> {
    hits.iter().map(|h| h.note.title.as_str()).collect()
}

#[test]
fn everything_is_pending_then_nothing() {
    let mut s = seeded();
    let jobs = s.next_to_embed(MODEL, 10).unwrap();
    assert_eq!(jobs.len(), 3);
    assert_eq!(
        jobs[0].text,
        embedding_text("Groceries", "eggs, coffee, bread")
    ); // newest first
    assert_eq!(s.index_status(MODEL).unwrap().indexed, 0);
    index_all(&mut s);
    assert!(s.next_to_embed(MODEL, 10).unwrap().is_empty());
    let st = s.index_status(MODEL).unwrap();
    assert_eq!((st.indexed, st.total), (3, 3));
}

#[test]
fn body_edit_needs_new_embedding_but_tag_edit_does_not() {
    let mut s = seeded();
    index_all(&mut s);
    s.update_note(
        3,
        NoteUpdate {
            tags: Some(vec!["food".into()]),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(
        s.next_to_embed(MODEL, 10).unwrap().is_empty(),
        "tag-only edit re-embedded"
    );
    assert_eq!(s.index_status(MODEL).unwrap().indexed, 3);

    s.update_note(
        3,
        NoteUpdate {
            body: Some("eggs and laptop".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let jobs = s.next_to_embed(MODEL, 10).unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].id, 3);
}

#[test]
fn stale_embedding_is_not_saved() {
    let mut s = seeded();
    let job = s.next_to_embed(MODEL, 1).unwrap().remove(0);
    s.update_note(
        job.id,
        NoteUpdate {
            body: Some("changed meanwhile".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let chunk = ChunkVector {
        start: 0,
        end: 3,
        vector: unit([1.0, 0.0, 0.0, 0.0]),
    };
    assert!(!s
        .save_embedding(MODEL, &job, std::slice::from_ref(&chunk))
        .unwrap());
    s.delete_note(job.id).unwrap();
    assert!(!s.save_embedding(MODEL, &job, &[chunk]).unwrap());
}

#[test]
fn meaning_search_ranks_and_cuts_off() {
    let mut s = seeded();
    index_all(&mut s);
    let hits = s
        .search_by_meaning(MODEL, &topic("how fast on my old laptop"), None, 10)
        .unwrap();
    assert_eq!(titles(&hits), vec!["Benchmarks"]);
    assert_eq!(hits[0].matched_by, MatchKind::Meaning);
    assert!(hits[0].similarity.unwrap() >= MIN_SIMILARITY);
    assert!(
        hits[0].snippet.contains("ThinkPad"),
        "snippet: {}",
        hits[0].snippet
    );
    assert!(
        !hits[0].snippet.contains("Benchmarks"),
        "title leaked into snippet"
    );
}

#[test]
fn meaning_search_respects_tags() {
    let mut s = seeded();
    index_all(&mut s);
    let q = topic("sqlite sync");
    assert_eq!(
        s.search_by_meaning(MODEL, &q, Some("meeting"), 10)
            .unwrap()
            .len(),
        1
    );
    assert!(s
        .search_by_meaning(MODEL, &q, Some("rust"), 10)
        .unwrap()
        .is_empty());
}

#[test]
fn hybrid_puts_agreement_first() {
    let mut s = seeded();
    s.create_note("Speed tips", "nothing about hardware", &[])
        .unwrap(); // word match only
    index_all(&mut s);
    // "speed" matches two notes by words; the query vector points at hardware.
    let q = topic("speed of the thinkpad");
    let hits = s
        .hybrid_search("speed", Some(&q), MODEL, SearchMode::Hybrid, None, 10)
        .unwrap();
    assert_eq!(hits[0].note.title, "Benchmarks");
    assert_eq!(hits[0].matched_by, MatchKind::Both);
    assert!(hits
        .iter()
        .any(|h| h.note.title == "Speed tips" && h.matched_by == MatchKind::Words));
}

#[test]
fn hybrid_finds_notes_that_share_no_words() {
    let mut s = seeded();
    index_all(&mut s);
    let q = topic("laptop");
    let hits = s
        .hybrid_search("laptop", Some(&q), MODEL, SearchMode::Hybrid, None, 10)
        .unwrap();
    assert_eq!(titles(&hits), vec!["Benchmarks"]);
    assert_eq!(hits[0].matched_by, MatchKind::Meaning);
}

#[test]
fn modes_and_missing_model() {
    let mut s = seeded();
    index_all(&mut s);
    let q = topic("laptop");
    assert!(s
        .hybrid_search("laptop", Some(&q), MODEL, SearchMode::Words, None, 10)
        .unwrap()
        .is_empty());
    assert_eq!(
        s.hybrid_search("laptop", Some(&q), MODEL, SearchMode::Meaning, None, 10)
            .unwrap()
            .len(),
        1
    );
    // No query vector yet (model still downloading): words only, meaning empty.
    assert_eq!(
        s.hybrid_search("eggs", None, MODEL, SearchMode::Hybrid, None, 10)
            .unwrap()
            .len(),
        1
    );
    assert!(s
        .hybrid_search("eggs", None, MODEL, SearchMode::Meaning, None, 10)
        .unwrap()
        .is_empty());
    assert!(s
        .hybrid_search("  ", Some(&q), MODEL, SearchMode::Hybrid, None, 10)
        .unwrap()
        .is_empty());
}

#[test]
fn related_notes_exclude_self_and_follow_deletes() {
    let mut s = seeded();
    s.create_note("More benchmarks", "tokens per second on the laptop", &[])
        .unwrap();
    index_all(&mut s);
    let rel = s.related_notes(MODEL, 2, 5).unwrap();
    assert_eq!(
        rel.iter()
            .map(|r| r.note.title.as_str())
            .collect::<Vec<_>>(),
        vec!["More benchmarks"]
    );
    assert!(rel[0].similarity > 0.9);
    s.delete_note(4).unwrap();
    assert!(s.related_notes(MODEL, 2, 5).unwrap().is_empty());
    assert!(s.related_notes(MODEL, 999, 5).unwrap().is_empty());
}

#[test]
fn switching_models_reindexes_everything() {
    let mut s = seeded();
    index_all(&mut s);
    assert_eq!(s.next_to_embed("other-model", 10).unwrap().len(), 3);
    assert_eq!(s.index_status("other-model").unwrap().indexed, 0);
    assert!(s
        .search_by_meaning("other-model", &topic("laptop"), None, 10)
        .unwrap()
        .is_empty());
}

#[test]
fn vectors_survive_reopening() {
    let dir = std::env::temp_dir().join(format!("pithpad-index-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("notes.db");
    {
        let mut s = Store::open(&path).unwrap();
        s.create_note("Benchmarks", "speed on the ThinkPad", &[])
            .unwrap();
        index_all(&mut s);
    }
    let s = Store::open(&path).unwrap();
    assert_eq!(
        s.search_by_meaning(MODEL, &topic("laptop"), None, 5)
            .unwrap()
            .len(),
        1
    );
    drop(s); // Windows can't delete an open database
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Indexes like the real embedder: a whole-note chunk, then one per sentence.
fn index_by_sentence(s: &mut Store) {
    loop {
        let jobs = s.next_to_embed(MODEL, 8).unwrap();
        if jobs.is_empty() {
            break;
        }
        for job in jobs {
            let mut chunks = vec![ChunkVector {
                start: 0,
                end: job.text.len(),
                vector: topic(&job.text),
            }];
            let mut start = 0;
            for (i, _) in job.text.match_indices(". ") {
                chunks.push(ChunkVector {
                    start,
                    end: i + 1,
                    vector: topic(&job.text[start..i + 1]),
                });
                start = i + 2;
            }
            chunks.push(ChunkVector {
                start,
                end: job.text.len(),
                vector: topic(&job.text[start..]),
            });
            assert!(s.save_embedding(MODEL, &job, &chunks).unwrap());
        }
    }
}

#[test]
fn ask_sources_quote_the_matching_sentences() {
    let mut s = Store::open_in_memory().unwrap();
    let filler = "We talked about the roadmap for a while. Lunch was late. ".repeat(4);
    s.create_note(
        "Kickoff",
        &format!("{filler}Imran benchmarks tokens on the ThinkPad. {filler}Conflicts mean the last write wins."),
        &[],
    )
    .unwrap();
    s.create_note("Groceries", "eggs, coffee, bread", &[])
        .unwrap();
    index_by_sentence(&mut s);

    let q = topic("how fast on my laptop");
    let src = s
        .ask_sources("how fast on my laptop", Some(&q), MODEL, 4, 120)
        .unwrap();
    assert_eq!(src.len(), 1, "groceries are not relevant");
    assert_eq!(src[0].note.title, "Kickoff");
    assert!(src[0].excerpt.contains("ThinkPad"), "{}", src[0].excerpt);
    assert!(!src[0].excerpt.contains("Lunch"), "{}", src[0].excerpt);
    assert!(src[0].excerpt.chars().count() <= 130);

    // Short notes go in whole; with no vector, keyword matches still count.
    let src = s.ask_sources("coffee", None, MODEL, 4, 120).unwrap();
    assert_eq!(src[0].excerpt, "eggs, coffee, bread");
}

#[test]
fn the_meaning_cut_off_can_be_changed() {
    let mut s = seeded();
    index_all(&mut s);
    let q = topic("how fast on my old laptop");
    assert_eq!(s.search_by_meaning(MODEL, &q, None, 10).unwrap().len(), 1);
    s.set_min_similarity(-1.0, -1.0);
    assert_eq!(s.search_by_meaning(MODEL, &q, None, 10).unwrap().len(), 3);
}

#[test]
fn clearing_the_index_queues_every_note_again() {
    let mut s = seeded();
    index_all(&mut s);
    assert!(s.next_to_embed(MODEL, 10).unwrap().is_empty());
    s.clear_index().unwrap();
    assert_eq!(s.next_to_embed(MODEL, 10).unwrap().len(), 3);
    assert!(s
        .search_by_meaning(MODEL, &topic("laptop"), None, 5)
        .unwrap()
        .is_empty());
}

#[test]
fn images_never_reach_the_ai() {
    let img = format!("![a cat](images/{}.png)", "ab".repeat(32));
    let mut s = Store::open_in_memory().unwrap();
    s.create_note("Groceries", &format!("eggs, coffee\n\n{img}\n\nbread"), &[])
        .unwrap();
    let jobs = s.next_to_embed(MODEL, 8).unwrap();
    assert_eq!(jobs[0].text, "Groceries\n\neggs, coffee\n\nbread");
    index_all(&mut s);
    let src = s.ask_sources("coffee", None, MODEL, 4, 120).unwrap();
    assert_eq!(src[0].excerpt, "eggs, coffee\n\nbread");
    assert!(!embedding_text("t", &img).contains("images/"));
}
