//! How busy the Shared Server's CPUs have been, from the one line a minute
//! that `cwh3-cpu-sample` adds to /var/lib/cwh3/cpu-history.

use serde::Serialize;

pub const HISTORY_PATH: &str = "/var/lib/cwh3/cpu-history";

/// A sample older than this isn't shown as the current value.
const CURRENT_FOR_SECONDS: i64 = 180;

/// One minute: the share of CPU time used and stolen, in percent, and the 1-minute load.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Sample {
    pub at: i64,
    pub used: f64,
    pub steal: f64,
    pub load: f64,
}

/// The samples in one slice of a chart: the highest of each, so short spikes
/// still show over long ranges, and the average use.
#[derive(Debug, PartialEq, Serialize)]
pub struct Slice {
    pub at: i64,
    pub used: f64,
    pub used_average: f64,
    pub steal: f64,
    pub load: f64,
    pub samples: usize,
}

/// The samples taken at or after `from`, oldest first. Lines that don't parse are skipped.
pub fn samples(history: &str, from: i64) -> Vec<Sample> {
    history
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let sample = Sample {
                at: fields.next()?.parse().ok()?,
                used: fields.next()?.parse().ok()?,
                steal: fields.next()?.parse().ok()?,
                load: fields.next()?.parse().ok()?,
            };
            (fields.next().is_none() && sample.at >= from).then_some(sample)
        })
        .collect()
}

/// The newest sample, if it was taken in the last few minutes.
pub fn latest(history: &str, now: i64) -> Option<Sample> {
    samples(history, now - CURRENT_FOR_SECONDS).last().copied()
}

/// The last `seconds` before `now` split into `count` equal slices, oldest first.
/// A slice with no samples is `None`, so the chart shows a gap.
pub fn slices(history: &str, now: i64, seconds: i64, count: usize) -> Vec<Option<Slice>> {
    let start = now - seconds;
    let width = seconds as f64 / count as f64;
    let mut grouped: Vec<Vec<Sample>> = vec![Vec::new(); count];
    for sample in samples(history, start) {
        let index = (((sample.at - start) as f64 / width).floor() as usize).min(count - 1);
        grouped[index].push(sample);
    }

    grouped
        .into_iter()
        .enumerate()
        .map(|(index, samples)| {
            if samples.is_empty() {
                return None;
            }
            let highest = |value: fn(&Sample) -> f64| samples.iter().map(value).fold(0.0, f64::max);
            let average = samples.iter().map(|sample| sample.used).sum::<f64>() / samples.len() as f64;

            Some(Slice {
                at: (start as f64 + (index + 1) as f64 * width).round() as i64,
                used: highest(|sample| sample.used),
                used_average: (average * 10.0).round() / 10.0,
                steal: highest(|sample| sample.steal),
                load: highest(|sample| sample.load),
                samples: samples.len(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const HISTORY: &str =
        "1000 10.0 0.0 0.50\n1060 30.0 2.5 1.20\nnot a sample\n1120 20.0 1.0 0.80\n1180 90.0 0.0 3.00\n";

    #[test]
    fn samples_are_read_from_the_history_skipping_bad_lines() {
        assert_eq!(samples(HISTORY, 0).len(), 4);
        assert_eq!(
            samples(HISTORY, 1100)[0],
            Sample {
                at: 1120,
                used: 20.0,
                steal: 1.0,
                load: 0.8
            }
        );
        assert_eq!(latest(HISTORY, 1200).map(|sample| sample.used), Some(90.0));
        assert_eq!(latest(HISTORY, 1500), None);
    }

    #[test]
    fn slices_keep_the_highest_values_and_the_average_use() {
        // 1000..1240 in two slices of 120 seconds.
        let slices = slices(HISTORY, 1240, 240, 2);
        let first = slices[0].as_ref().unwrap();
        let second = slices[1].as_ref().unwrap();

        assert_eq!(
            (first.at, first.used, first.used_average, first.steal, first.samples),
            (1120, 30.0, 20.0, 2.5, 2)
        );
        assert_eq!((second.used, second.load), (90.0, 3.0));
        assert!(super::slices(HISTORY, 5000, 240, 4).iter().all(Option::is_none));
    }
}
