//! A fake library for UI benchmarks and tests, saved like scanned tracks.

use std::collections::HashSet;
use std::time::{Duration, UNIX_EPOCH};

use lune_core::{Library, NewTrack, ScanWrite, TrackMeta};

const BATCH_SIZE: usize = 5000;

const WORDS: &[&str] = &[
    "Midnight",
    "Echo",
    "River",
    "Glass",
    "Northern",
    "Sól",
    "Velvet",
    "Static",
    "Paper",
    "Hollow",
    "Neon",
    "Café",
    "Winter",
    "Signal",
    "Golden",
    "Distant",
    "Ninety",
    "Örbit",
    "Fever",
    "Lantern",
    "Satellite",
    "Quiet",
    "Electric",
    "Harbor",
    "Ghost",
    "Summer",
    "Concrete",
    "Wildflower",
    "Machine",
    "Ocean",
];

/// splitmix64: deterministic, so every generated library is the same.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn words(&mut self, max: u64) -> String {
        let count = 1 + self.below(max);
        (0..count)
            .map(|_| WORDS[self.below(WORDS.len() as u64) as usize])
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// Fills an empty library with `tracks` fake rows (no media files). The
/// paths are relative, so no scan root ever covers them.
pub fn generate(library: &mut Library, tracks: usize) -> anyhow::Result<()> {
    let existing = library.stats()?.tracks;
    if existing > 0 {
        anyhow::bail!(
            "the library already has {existing} tracks; a synthetic library needs an empty one"
        );
    }
    let mut rows = rows(tracks).into_iter().peekable();
    while rows.peek().is_some() {
        library.apply_scan_write(ScanWrite::new_tracks(rows.by_ref().take(BATCH_SIZE)))?;
    }
    Ok(())
}

/// Artists with 1 to 10 albums of 6 to 15 tracks, some on two discs, with
/// varied string lengths, featured artists, and a few missing titles and years.
fn rows(tracks: usize) -> Vec<NewTrack> {
    let mut rng = Rng(0x5eed);
    let mut out = Vec::with_capacity(tracks);
    let mut artist = 0;
    while out.len() < tracks {
        artist += 1;
        let artist_name = format!("{} {artist}", rng.words(3));
        let mut titles = HashSet::new();
        for album in 1..=1 + rng.below(10) {
            // Equal titles would merge into one album (same identity).
            let album_title = loop {
                let title = rng.words(4);
                if titles.insert(title.clone()) {
                    break title;
                }
            };
            let discs = if rng.below(10) == 0 { 2 } else { 1 };
            let per_disc = 6 + rng.below(10);
            let base_year = 1960 + rng.below(65) as i32;
            for disc in 1..=discs {
                for track in 1..=per_disc {
                    if out.len() == tracks {
                        return out;
                    }
                    let meta = TrackMeta {
                        title: (rng.below(50) != 0).then(|| rng.words(5)),
                        artist: Some(if rng.below(8) == 0 {
                            format!("{artist_name} feat. {}", rng.words(2))
                        } else {
                            artist_name.clone()
                        }),
                        album_artist: Some(artist_name.clone()),
                        album: Some(album_title.clone()),
                        track_no: Some(track as u32),
                        disc_no: (discs > 1).then_some(disc as u32),
                        year: (rng.below(10) != 0).then(|| base_year + rng.below(3) as i32),
                        duration_ms: 60_000 + rng.below(480_000),
                        codec: "flac".to_owned(),
                        sample_rate: Some(44_100),
                        bitrate_kbps: Some(900 + rng.below(300) as u32),
                        ..Default::default()
                    };
                    out.push(NewTrack {
                        path: format!(
                            "synthetic/artist-{artist}/album-{album}/{disc}-{track:02}.flac"
                        ),
                        modified: None,
                        size: 0,
                        added: Some(UNIX_EPOCH + Duration::from_nanos(out.len() as u64)),
                        meta,
                    });
                }
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "tests/synthetic_test.rs"]
mod tests;
