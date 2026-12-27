//! How much of the Shared Server's memory has been in use, from the one line a
//! minute that `cwh3-memory-sample` adds to /var/lib/cwh3/memory-history.

use serde::Serialize;

use crate::support::history;

pub const HISTORY_PATH: &str = "/var/lib/cwh3/memory-history";

/// One minute. Bytes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    pub at: i64,
    pub in_use: u64,
    pub swap_used: u64,
}

/// The samples in one slice of a chart: the highest of each, so short spikes
/// still show over long ranges, and the average in use. Bytes.
#[derive(Debug, PartialEq, Serialize)]
pub struct Slice {
    pub at: i64,
    pub in_use: u64,
    pub in_use_average: u64,
    pub swap_used: u64,
}

/// The samples taken at or after `from`, oldest first. Lines that don't parse are skipped.
pub fn samples(history: &str, from: i64) -> Vec<Sample> {
    history
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let at = fields.next()?.parse().ok()?;
            let mut bytes = || fields.next()?.parse::<u64>().ok()?.checked_mul(1024);
            let sample = Sample {
                at,
                in_use: bytes()?,
                swap_used: bytes()?,
            };
            (fields.next().is_none() && sample.at >= from).then_some(sample)
        })
        .collect()
}

/// The last `seconds` before `now` split into `count` equal slices, oldest first.
/// A slice with no samples is `None`, so the chart shows a gap.
pub fn slices(history: &str, now: i64, seconds: i64, count: usize) -> Vec<Option<Slice>> {
    let samples = samples(history, now - seconds);
    history::slices(
        samples,
        |sample| sample.at,
        now,
        seconds,
        count,
        |at, samples| {
            let highest = |value: fn(&Sample) -> u64| samples.iter().map(value).max().unwrap_or(0);

            Slice {
                at,
                in_use: highest(|sample| sample.in_use),
                in_use_average: samples.iter().map(|sample| sample.in_use).sum::<u64>() / samples.len() as u64,
                swap_used: highest(|sample| sample.swap_used),
            }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const HISTORY: &str = "1000 100 0\n1060 300 20\nnot a sample\n1090 1 2 3\n1120 200 10\n";

    #[test]
    fn samples_are_read_from_the_history_skipping_bad_lines() {
        assert_eq!(samples(HISTORY, 0).len(), 3);
        assert_eq!(
            samples(HISTORY, 1100),
            [Sample {
                at: 1120,
                in_use: 200 * 1024,
                swap_used: 10 * 1024
            }]
        );
    }

    #[test]
    fn slices_keep_the_highest_values_and_the_average_in_use() {
        // 1000..1360 in three slices of 120 seconds.
        let slices = slices(HISTORY, 1360, 360, 3);

        assert_eq!(
            slices[0],
            Some(Slice {
                at: 1120,
                in_use: 300 * 1024,
                in_use_average: 200 * 1024,
                swap_used: 20 * 1024
            })
        );
        assert_eq!(slices[1].as_ref().map(|slice| slice.in_use), Some(200 * 1024));
        assert_eq!(slices[2], None);
    }
}
