use crate::{catalog::Track, ui::playback_bpm};
use std::cmp::Ordering;

const MODERN_YEAR: i32 = 1960;
const RECENT_YEAR: i32 = 2000;
const RECENT_WINDOW: u32 = 10;

pub(super) fn is_modern(year: Option<i32>) -> bool {
    year.is_some_and(|year| year >= MODERN_YEAR)
}

pub(super) fn same_era(reference: Option<i32>, candidate: Option<i32>) -> bool {
    reference.is_none()
        || candidate.is_some_and(|year| is_modern(reference) == (year >= MODERN_YEAR))
}

pub(super) fn tempo(track: &Track) -> Option<f64> {
    playback_bpm(track.bpm, track.audio.speed)
}

#[derive(Clone, Copy)]
pub(super) struct TrackProfile {
    pub year: Option<i32>,
    pub instrumental: bool,
    pub bpm: Option<f64>,
}

impl From<&Track> for TrackProfile {
    fn from(track: &Track) -> Self {
        Self {
            year: track.year,
            instrumental: track.is_instrumental(),
            bpm: tempo(track),
        }
    }
}

pub(super) struct TrackFit {
    different_era: bool,
    outside_window: bool,
    different_voice: bool,
    bpm_distance: f64,
    year_distance: u32,
}

impl TrackProfile {
    pub fn fit(self, candidate: &Track) -> TrackFit {
        let year_distance = self
            .year
            .zip(candidate.year)
            .map_or(u32::MAX, |(left, right)| left.abs_diff(right));
        let modern = is_modern(self.year);
        TrackFit {
            different_era: !same_era(self.year, candidate.year),
            outside_window: match self.year {
                Some(year) if year >= RECENT_YEAR => year_distance > RECENT_WINDOW,
                Some(year) if year < MODERN_YEAR => year_distance > 2,
                _ => false,
            },
            different_voice: self.instrumental != candidate.is_instrumental(),
            bpm_distance: if modern {
                self.bpm
                    .zip(tempo(candidate))
                    .map_or(f64::INFINITY, |(left, right)| (left - right).abs())
            } else {
                f64::INFINITY
            },
            year_distance,
        }
    }
}

impl TrackFit {
    pub fn compare(&self, other: &Self) -> Ordering {
        (
            self.different_era,
            self.outside_window,
            self.different_voice,
        )
            .cmp(&(
                other.different_era,
                other.outside_window,
                other.different_voice,
            ))
            .then_with(|| self.bpm_distance.total_cmp(&other.bpm_distance))
            .then_with(|| self.year_distance.cmp(&other.year_distance))
            .reverse()
    }
}
