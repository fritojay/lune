use std::path::PathBuf;

use lune_core::{Gains, Grouping, ListTrack};
use proptest::prelude::*;

use super::*;

use crate::test_util::list_track;

fn gains(track_gain: f32) -> Gains {
    Gains {
        track_gain: Some(track_gain),
        ..Gains::default()
    }
}

fn queued(track_ids: &[i64]) -> Vec<QueueItem> {
    (0..)
        .zip(track_ids)
        .map(|(slot, &track_id)| QueueItem {
            slot: SlotId(slot),
            track_id,
            path: PathBuf::from(format!("queued {track_id}")),
            replaygain: gains(-(track_id as f32)),
        })
        .collect()
}

proptest! {
    #[test]
    fn a_selection_is_its_rows_in_list_order_once_each_without_rows_past_the_end(
        albums in prop::collection::vec(1..4i64, 0..6),
        queue in prop::collection::vec(0..9i64, 0..6),
        source in prop::sample::select(TrackSource::ALL.to_vec()),
        rows in prop::collection::vec(prop_oneof![0..9usize, Just(usize::MAX)], 0..8),
    ) {
        let catalog = Catalog::new(
            (1..)
                .zip(&albums)
                .map(|(id, &album)| ListTrack {
                    replaygain: gains(id as f32),
                    ..list_track(id, album, None)
                })
                .collect(),
        );
        let view = catalog.view(Grouping::AlbumArtist, &lune_core::TrackFilter::All);
        let queue = queued(&queue);
        let selection = Selection::new(source, rows.iter().copied());
        let rows = |row: usize| rows.contains(&row);
        let expected: Vec<TrackRef> = match source {
            TrackSource::View => (0..)
                .zip(&view.tracks)
                .filter(|(row, _)| rows(*row))
                .map(|(_, &i)| {
                    let track = catalog.track(i).unwrap();
                    TrackRef {
                        id: track.id,
                        path: track.path.clone(),
                        replaygain: gains(track.id as f32),
                    }
                })
                .collect(),
            TrackSource::Queue => (0..)
                .zip(&queue)
                .filter(|(row, _)| rows(*row))
                .map(|(_, item)| TrackRef {
                    id: item.track_id,
                    path: item.path.clone(),
                    replaygain: gains(-(item.track_id as f32)),
                })
                .collect(),
        };
        prop_assert_eq!(selection.tracks(&catalog, &view, &queue), expected);
    }
}

#[test]
fn an_unknown_list_name_is_no_source() {
    assert_eq!(TrackSource::from_name("playlist"), None);
    assert_eq!(TrackSource::from_name(""), None);
}
