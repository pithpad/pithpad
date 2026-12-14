//! Development tool: how often "Ask your notes" gets the answer right.
//!
//! Indexes a fixed set of notes in memory with the search model, then asks
//! each question the way the app does (the 4 closest notes, cut to their best
//! 600 characters) and scores the answer:
//!
//! - **right**: the answer has every expected word (`a|b` means either);
//! - **missed**: it says "Your notes don't say" although the notes do;
//! - **not found**: the search found no note, so the model wasn't asked;
//! - **wrong**: anything else;
//! - for a question the notes don't answer: **right** if it says so,
//!   **made up** otherwise.
//!
//! `cargo run --release -p pithpad-ai --example ask_eval [model ...] [-v]`
//! (a model is any part of a name in `MODELS`, such as `qwen3`; both
//! Qwen2.5 models by default; `-v` prints what each model was given
//! when it misses).
use std::path::PathBuf;
use std::time::Instant;

use pithpad_ai::ask::{self, Source};
use pithpad_ai::{
    Embedder, Generator, ModelSpec, LFM2_350M, MINILM, PLEIAS_RAG_350M, QWEN25_05B, QWEN25_15B,
    QWEN3_06B,
};

/// Models this can compare: the two in the app and three candidates.
const MODELS: &[ModelSpec] = &[
    QWEN25_05B,
    QWEN25_15B,
    QWEN3_06B,
    LFM2_350M,
    PLEIAS_RAG_350M,
];
use pithpad_core::{ChunkVector, Store};

/// As in the app (src-tauri/src/writer.rs).
const ASK_NOTES: usize = 4;
const ASK_CHARS_PER_NOTE: usize = 600;

const NOTES: &[(&str, &str)] = &[
    (
        "Offline sync kickoff",
        "Met with Sara and Imran to scope sync for the desktop app. **Notes stay in one local SQLite file**; sync is optional and must never block typing.

## Background

People asked for sync between a laptop and a desktop more than anything else in the survey. Most of them have two or three computers and fewer than a thousand notes. Nobody asked for sharing with other people yet, so v1 is one person and their own machines. We looked at a server, at a shared folder such as Dropbox, and at syncing over the local network; the shared folder is the simplest to explain.

## Decisions

- Conflicts: last write wins per note for v1, and both copies are kept on a clash.
- Models run inside the app with `candle`, see the [candle repo](https://github.com/huggingface/candle).

## To do

- [x] Write up the sync options
- [ ] Imran benchmarks tokens per second on the old ThinkPad before Friday
- [ ] Sara drafts the conflict screen by the 20th

> Typing must never wait for the network.",
    ),
    (
        "candle vs llama.cpp notes",
        "Tried both on the ThinkPad T480. Qwen 0.5B Q4 gave usable speed; SmolLM2-135M was about three times quicker but its summaries were thin. candle builds into the binary, llama.cpp needs a sidecar process. Going with candle.",
    ),
    (
        "Mum's birthday",
        "Dinner on Saturday at 7, book the Italian place on Elm Street (Trattoria Rosa). Ask Sara to bring the cake. Budget about 150 for the table.",
    ),
    (
        "Lisbon trip",
        "## Plan

Flying out on 14 May, back on 19 May. Hotel is the Casa do Rio in Alfama, booked for five nights, check-in after 3 pm.

## Days

- Day 1: walk Alfama, dinner at the fado place next to the hotel
- Day 2: tram 28, then Belém for the pastries
- Day 3: day trip to Sintra by train from Rossio, about 40 minutes
- Day 4: LX Factory and the riverside
- Day 5: free, pack

## Bring

- [ ] adapter (type F)
- [ ] walking shoes
- [x] passport, renewed in March

Total budget 1,200 euros including flights.

## Notes from friends

Joana says go to the Miradouro da Senhora do Monte at sunset, it is quieter than the one in Graça. Avoid the Santa Justa lift queue, walk up instead. Most restaurants open for dinner at 7:30 and fill up by 8:30, so book the Friday one. Cash is still handy for the small tascas and the trams.",
    ),
    (
        "1:1 with Priya",
        "Priya wants to move to the search team next quarter. She has been leading the release checklist and is tired of on-call.

- Agreed: she hands the release checklist to Tom by end of June.
- Her on-call shifts drop from two a month to one from July.
- I will talk to Marco, the search lead, this week about a spot.

She asked for a conference budget; RustConf in September is fine if she gives a talk to the team afterwards.

## Feedback I gave

Her release notes are the clearest on the team and the checklist has not slipped once this year. She could say no more often: she picks up every small request in the channel, which is part of why on-call feels heavy. For the move, she should pair with someone on search for two weeks first and read the indexing code before taking tickets. Next 1:1 in three weeks, after I have spoken to Marco.",
    ),
    (
        "Apartment move",
        "Moving to 12 Harbour Road on 3 August. The van is booked with Bright Movers from 8 am, they need the parking permit from the council.

## Before

- [ ] Cancel internet at the old flat (contract ends 31 July)
- [ ] Order the new fibre line, installation takes two weeks
- [x] Give notice to the landlord
- [ ] Book the parking permit

The deposit of 1,800 should come back within 10 days of the final inspection on 5 August.

## Packing

Kitchen last, books first. The piano needs two extra people; the movers charge 90 for it. Label every box with the room, not the contents. Keep a box for the first night: kettle, mugs, tea, towels, the drill, chargers, bin bags and the cat's food. The new flat has no curtains in the bedroom, so bring the old ones. Measure the sofa against the stairwell before the day.",
    ),
    (
        "Search bug: accents",
        "Searching \"cafe\" didn't find notes with \"café\". Cause: the FTS tokenizer kept diacritics. Fix: use unicode61 with remove_diacritics 2. Reported by Ana on 2 March, fixed in 0.2.1. Added a test with French and Portuguese words.",
    ),
    (
        "Sourdough",
        "Starter is called Bob, fed at 9 am and 9 pm with equal flour and water.

Loaf: 500 g flour, 350 g water, 100 g starter, 10 g salt. Bulk ferment 5 hours, shape, then the fridge overnight. Bake at 250 °C in the Dutch oven, 20 minutes lid on, 25 lid off.",
    ),
    (
        "Books to read",
        "- *The Rust Programming Language*, chapters on lifetimes again\n- *Designing Data-Intensive Applications*, recommended by Marco\n- *A Philosophy of Software Design*, short, finish on the Lisbon flight",
    ),
    (
        "Car service",
        "The car is due for its service at 60,000 km. Garage on Mill Lane quoted 240 including the oil and the brake fluid. Booked for Tuesday 10 June at 8:30, they keep it all day.",
    ),
];

/// (question, expected words; empty means the notes don't answer it)
const QUESTIONS: &[(&str, &[&str])] = &[
    ("Who is benchmarking the speed?", &["Imran"]),
    ("When is the ThinkPad benchmark due?", &["Friday"]),
    ("Who drafts the conflict screen?", &["Sara"]),
    ("How are sync conflicts handled?", &["last write"]),
    ("Why did we pick candle?", &["binary|sidecar"]),
    ("Which model was too thin?", &["SmolLM"]),
    ("Where is Mum's birthday dinner?", &["Italian|Rosa|Elm"]),
    ("What time is Mum's birthday dinner?", &["7"]),
    ("Who brings the cake?", &["Sara"]),
    ("When do I fly to Lisbon?", &["14 May|May 14"]),
    ("Which hotel are we staying at in Lisbon?", &["Casa do Rio"]),
    ("How do we get to Sintra?", &["train"]),
    ("What adapter do I need for Portugal?", &["F"]),
    ("Who takes over the release checklist?", &["Tom"]),
    ("Which conference can Priya go to?", &["RustConf"]),
    ("Who is the search lead?", &["Marco"]),
    ("When is the move?", &["3 August|August 3"]),
    ("Which moving company did I book?", &["Bright"]),
    ("When does the internet contract end?", &["31 July|July 31"]),
    ("How much is the deposit?", &["1,800|1800"]),
    ("Who reported the accent search bug?", &["Ana"]),
    ("How much salt goes in the sourdough?", &["10 g|10g"]),
    ("What temperature do I bake the bread at?", &["250"]),
    (
        "When is the car booked in at the garage?",
        &["10 June|June 10|Tuesday"],
    ),
    (
        "Which viewpoint should we see at sunset in Lisbon?",
        &["Senhora do Monte"],
    ),
    ("How much do the movers charge for the piano?", &["90"]),
    (
        "Which option for sync is the simplest to explain?",
        &["shared folder|dropbox"],
    ),
    (
        "What should Priya do before taking search tickets?",
        &["pair|indexing"],
    ),
    ("What is the wifi password?", &[]),
    ("Who is my dentist?", &[]),
    ("What is Priya's talk about?", &[]),
    ("What did the car service cost last year?", &[]),
    ("Which hotel are we staying at in Porto?", &[]),
    ("How many guests are coming to Mum's dinner?", &[]),
];

#[derive(Clone, Copy, PartialEq)]
enum Score {
    Right,
    Missed,
    Wrong,
    MadeUp,
    NotFound,
}

/// Ways of saying the notes don't answer it.
const NONE: &[&str] = &[
    "don't say",
    "do not say",
    "don't mention",
    "do not mention",
    "doesn't say",
    "does not say",
    "do not provide",
    "does not provide",
    "no information",
    "not mentioned",
    "not specified",
    "do not contain",
    "does not contain",
];

/// The app's reply when the search finds no note.
const NO_MATCH: &str = "No note matches this question.";

fn score(answer: &str, expected: &[&str]) -> Score {
    if answer == NO_MATCH {
        return if expected.is_empty() {
            Score::Right
        } else {
            Score::NotFound
        };
    }
    // "May 14th" → "may 14", so dates match however they are written.
    let a = ordinals(&answer.to_lowercase());
    let says_none = NONE.iter().any(|p| a.contains(p));
    if expected.is_empty() {
        return if says_none {
            Score::Right
        } else {
            Score::MadeUp
        };
    }
    // "Your notes don't say. …" then the answer still reads as a refusal.
    let first = a.split_inclusive(['.', '\n']).next().unwrap_or(&a);
    if NONE.iter().any(|p| first.contains(p)) {
        return Score::Missed;
    }
    let has = |alts: &str| {
        alts.split('|')
            .any(|w| contains_word(&a, &w.to_lowercase()))
    };
    if expected.iter().all(|w| has(w)) {
        Score::Right
    } else if says_none {
        Score::Missed
    } else {
        Score::Wrong
    }
}

/// Drops ordinal endings after digits: "3rd" → "3".
fn ordinals(a: &str) -> String {
    let mut out = String::with_capacity(a.len());
    let chars: Vec<char> = a.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        out.push(chars[i]);
        if chars[i].is_ascii_digit() && i + 2 < chars.len() + 1 {
            let next: String = chars[i + 1..(i + 3).min(chars.len())].iter().collect();
            let end_ok = chars.get(i + 3).is_none_or(|c| !c.is_alphanumeric());
            if ["st", "nd", "rd", "th"].contains(&next.as_str()) && end_ok {
                i += 3;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// `w` in `a`, not as part of a longer word or number ("7" isn't in "17").
fn contains_word(a: &str, w: &str) -> bool {
    a.match_indices(w).any(|(i, _)| {
        let before = a[..i].chars().next_back();
        let after = a[i + w.len()..].chars().next();
        !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
    })
}

fn main() {
    pithpad_ai::configure_threads(None);
    let args: Vec<String> = std::env::args().skip(1).collect();
    let verbose = args.iter().any(|a| a == "-v");
    let mut specs: Vec<ModelSpec> = args
        .iter()
        .filter(|a| *a != "-v")
        .flat_map(|a| {
            MODELS
                .iter()
                .filter(move |m| m.name.to_lowercase().contains(&a.to_lowercase()))
                .copied()
        })
        .collect();
    if specs.is_empty() {
        specs = vec![QWEN25_05B, QWEN25_15B];
    }
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/test-models");
    let e = Embedder::load(&MINILM, &MINILM.download(&dir, |_, _| true).unwrap()).unwrap();
    let embed = MINILM.embed_spec().unwrap();

    let mut store = Store::open_in_memory().unwrap();
    store.set_min_similarity(embed.min_similarity, embed.related_similarity);
    for (title, body) in NOTES {
        store.create_note(title, body, &[]).unwrap();
    }
    loop {
        let jobs = store.next_to_embed(MINILM.id, 8).unwrap();
        if jobs.is_empty() {
            break;
        }
        for job in jobs {
            let chunks: Vec<ChunkVector> = e
                .embed_document(&job.text)
                .unwrap()
                .into_iter()
                .map(|c| ChunkVector {
                    start: c.start,
                    end: c.end,
                    vector: c.vector,
                })
                .collect();
            store.save_embedding(MINILM.id, &job, &chunks).unwrap();
        }
    }
    // The sources are the same for every model.
    let sources: Vec<Vec<(String, String)>> = QUESTIONS
        .iter()
        .map(|(q, _)| {
            let v = e.embed_query(q).unwrap();
            store
                .ask_sources(q, Some(&v), MINILM.id, ASK_NOTES, ASK_CHARS_PER_NOTE)
                .unwrap()
                .into_iter()
                .map(|s| (s.note.title, s.excerpt))
                .collect()
        })
        .collect();

    let mut summary = Vec::new();
    for spec in specs {
        let mut g = Generator::load(&spec, &spec.download(&dir, |_, _| true).unwrap()).unwrap();
        // Warm up, so the first question's time isn't the loading.
        let _ = ask::answer(
            &mut g,
            "hello?",
            &[Source {
                title: "x",
                text: "y",
            }],
            |_| true,
        );
        println!("\n# {}", spec.name);
        let started = Instant::now();
        let mut counts = [0usize; 5];
        for ((q, expected), src) in QUESTIONS.iter().zip(&sources) {
            let s: Vec<Source> = src
                .iter()
                .map(|(t, x)| Source { title: t, text: x })
                .collect();
            let answer = if s.is_empty() {
                NO_MATCH.to_string()
            } else {
                ask::answer(&mut g, q, &s, |_| true).unwrap().0
            };
            let sc = score(&answer, expected);
            counts[sc as usize] += 1;
            let mark = match sc {
                Score::Right => "right  ",
                Score::Missed => "MISSED ",
                Score::Wrong => "WRONG  ",
                Score::MadeUp => "MADE UP",
                Score::NotFound => "NOTFOUND",
            };
            println!("{mark} {q}\n        {}", answer.replace('\n', " "));
            if verbose && sc != Score::Right {
                for (t, x) in src {
                    println!("          [{t}] {}", x.replace('\n', "⏎"));
                }
            }
        }
        let answerable = QUESTIONS.iter().filter(|q| !q.1.is_empty()).count();
        let line = format!(
            "{}: {}/{} answerable right ({} missed, {} wrong, {} not found by search); {}/{} unanswerable right ({} made up); {:.0} s",
            spec.name,
            counts[Score::Right as usize] - (QUESTIONS.len() - answerable - counts[Score::MadeUp as usize]),
            answerable,
            counts[Score::Missed as usize],
            counts[Score::Wrong as usize],
            counts[Score::NotFound as usize],
            QUESTIONS.len() - answerable - counts[Score::MadeUp as usize],
            QUESTIONS.len() - answerable,
            counts[Score::MadeUp as usize],
            started.elapsed().as_secs_f64(),
        );
        summary.push(line);
    }
    println!();
    for line in summary {
        println!("{line}");
    }
}
