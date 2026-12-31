//! Voice typing: speech in, words out, with TinyASR on the CPU. Audio is
//! only ever held in memory.

use std::io::Read;
use std::path::Path;
use std::time::Instant;

use tinyasr::{Event, Files, Models, Options, Session, Word};

use crate::download::{ModelKind, ModelSpec};
use crate::error::{Error, Result};

/// What the recognizer listens to: mono samples from -1 to 1 at this rate.
pub const SAMPLE_RATE: u32 = tinyasr::SAMPLE_RATE;

/// A loaded speech model. Read-only: one can serve many dictations.
pub struct Recognizer {
    models: Models,
    lang: &'static str,
}

impl Recognizer {
    /// Loads the files of a [`ModelKind::Speech`] model, in the order of
    /// `ModelSpec::files`.
    pub fn load(spec: &ModelSpec, files: &[impl AsRef<Path>], threads: usize) -> Result<Self> {
        let (ModelKind::Speech { lang }, [asr, vad]) = (spec.kind, files) else {
            return Err(Error::BadModel(format!("{} isn't speech", spec.name)));
        };
        let (asr, vad) = (unzip(asr.as_ref())?, unzip(vad.as_ref())?);
        let mut models = Models::load(Files {
            asr: &asr,
            vad: &vad,
        })
        .map_err(|e| Error::BadModel(format!("{}: {e}", spec.name)))?;
        models.set_threads(threads.max(1));
        Ok(Self { models, lang })
    }

    /// Starts listening.
    pub fn dictation(&self) -> Result<Dictation<'_>> {
        let start = Instant::now();
        let options = Options {
            // Lets it re-check the open sentence less often on a slow CPU.
            clock: Some(Box::new(move || start.elapsed().as_secs_f64())),
            ..Default::default()
        };
        let session = Session::new(&self.models, self.lang, options).map_err(Error::BadModel)?;
        Ok(Dictation { session })
    }
}

fn unzip(path: &Path) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(std::fs::File::open(path)?).read_to_end(&mut out)?;
    Ok(out)
}

/// News from a [`Dictation`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Heard {
    /// Finished words: they follow all earlier finished ones and never
    /// change.
    pub text: String,
    /// The sentence being spoken, replacing the previous one: may still
    /// change. `None` if there is no news about it.
    pub open: Option<String>,
}

/// One stretch of listening.
pub struct Dictation<'m> {
    session: Session<'m>,
}

impl Dictation<'_> {
    /// Takes the next samples ([`SAMPLE_RATE`], mono). A call can take a
    /// few hundred milliseconds, so don't make it from an audio callback.
    pub fn push(&mut self, samples: &[f32]) -> Heard {
        heard(self.session.push(samples))
    }

    /// Ends it, and returns the words that were still open.
    pub fn finish(mut self) -> String {
        heard(self.session.finish()).text
    }
}

fn heard(events: Vec<Event>) -> Heard {
    let mut out = Heard::default();
    for e in events {
        match e {
            Event::Commit(words) => {
                append(&mut out.text, &words);
                // What was open is now finished.
                out.open = Some(String::new());
            }
            Event::Partial { open, tail } => {
                let mut text = String::new();
                append(&mut text, &open);
                append(&mut text, &tail);
                out.open = Some(text);
            }
            // Replace only comes with a paragraph model, which isn't loaded.
            Event::Replace(_) | Event::Eou { .. } => {}
        }
    }
    out
}

fn append(text: &mut String, words: &[Word]) {
    for w in words {
        if !w.join && !text.is_empty() {
            text.push(' ');
        }
        text.push_str(&w.text);
    }
}

/// Turns a microphone's sample rate into [`SAMPLE_RATE`], as audio arrives.
/// A windowed-sinc low-pass filter keeps sounds above 8 kHz from folding
/// back into the speech.
pub struct Resampler {
    /// Output samples per `down` input samples.
    up: usize,
    down: usize,
    /// One filter per position between two input samples.
    filters: Vec<Vec<f32>>,
    /// Input not used up yet; starts with half a filter of silence.
    buffer: Vec<f32>,
    /// Which filter the next output sample uses.
    phase: usize,
}

impl Resampler {
    pub fn new(rate: u32) -> Self {
        let gcd = |mut a: u32, mut b: u32| {
            while b > 0 {
                (a, b) = (b, a % b);
            }
            a
        };
        let rate = rate.max(1);
        let g = gcd(rate, SAMPLE_RATE);
        let (up, down) = ((SAMPLE_RATE / g) as usize, (rate / g) as usize);
        // Cut-off, as a share of the input rate's own limit.
        let cut = (up as f64 / down as f64).min(1.0) * 0.95;
        let half = (16.0 / cut).ceil() as usize;
        let filters = (0..up)
            .map(|p| {
                let taps: Vec<f64> = (0..2 * half)
                    .map(|i| {
                        let x = i as f64 - (half as f64 - 1.0) - p as f64 / up as f64;
                        let sinc = if x.abs() < 1e-9 {
                            1.0
                        } else {
                            let a = std::f64::consts::PI * x * cut;
                            a.sin() / a
                        };
                        let window = 0.5 + 0.5 * (std::f64::consts::PI * x / half as f64).cos();
                        sinc * window
                    })
                    .collect();
                let sum: f64 = taps.iter().sum();
                taps.iter().map(|t| (t / sum) as f32).collect()
            })
            .collect();
        Self {
            up,
            down,
            filters,
            buffer: vec![0.0; half - 1],
            phase: 0,
        }
    }

    pub fn push(&mut self, input: &[f32]) -> Vec<f32> {
        if self.up == self.down {
            return input.to_vec();
        }
        self.buffer.extend_from_slice(input);
        let taps = self.filters[0].len();
        let mut out = Vec::with_capacity(input.len() * self.up / self.down + 1);
        let mut at = 0;
        while at + taps <= self.buffer.len() {
            let window = &self.buffer[at..at + taps];
            let filter = &self.filters[self.phase];
            out.push(window.iter().zip(filter).map(|(a, b)| a * b).sum());
            self.phase += self.down;
            at += self.phase / self.up;
            self.phase %= self.up;
        }
        self.buffer.drain(..at.min(self.buffer.len()));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, hz: f64, seconds: f64) -> Vec<f32> {
        (0..(rate as f64 * seconds) as usize)
            .map(|i| (std::f64::consts::TAU * hz * i as f64 / rate as f64).sin() as f32)
            .collect()
    }

    fn loudness(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
    }

    #[test]
    fn resampling_keeps_speech_and_drops_what_would_fold_back() {
        for rate in [8_000, 22_050, 44_100, 48_000, 96_000] {
            let mut r = Resampler::new(rate);
            // In uneven pieces, as a sound card hands them over.
            let out: Vec<f32> = tone(rate, 1000.0, 1.0)
                .chunks(441)
                .flat_map(|c| r.push(c))
                .collect();
            assert!(
                (15_900..=16_000).contains(&out.len()),
                "{rate}: {}",
                out.len()
            );
            // The same tone, sample for sample, once past the start.
            let want = tone(SAMPLE_RATE, 1000.0, 1.0);
            for i in 200..15_800 {
                assert!((out[i] - want[i]).abs() < 0.02, "{rate} at {i}");
            }
            if rate > 24_000 {
                let high = Resampler::new(rate).push(&tone(rate, 11_000.0, 1.0));
                assert!(loudness(&high[200..]) < 0.01, "{rate}");
            }
        }
        let same = tone(16_000, 440.0, 0.1);
        assert_eq!(Resampler::new(16_000).push(&same), same);
    }

    #[test]
    fn words_join_into_text() {
        let word = |text: &str, join| Word {
            text: text.into(),
            start: 0.0,
            end: 0.0,
            join,
        };
        let h = heard(vec![
            Event::Partial {
                open: vec![word("Hello", false)],
                tail: vec![word("wor", false)],
            },
            Event::Commit(vec![word("Hello", false), word("world.", false)]),
            Event::Partial {
                open: vec![],
                tail: vec![word("Next", false), word("up", true)],
            },
        ]);
        assert_eq!(h.text, "Hello world.");
        assert_eq!(h.open.as_deref(), Some("Nextup"));
        assert_eq!(heard(vec![]), Heard::default());
    }

    #[test]
    fn only_speech_models_load() {
        let none: [&str; 0] = [];
        assert!(Recognizer::load(&crate::MINILM, &none, 1).is_err());
        assert!(Recognizer::load(&crate::SPEECH_EN, &["/nowhere", "/nowhere"], 1).is_err());
    }
}
