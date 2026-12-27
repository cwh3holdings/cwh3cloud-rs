//! What the server's every-minute history files (CPU and memory) have in
//! common: the ranges their pages offer and how a chart is split into slices.

/// A sample older than this isn't shown as the current value.
pub const CURRENT_FOR_SECONDS: i64 = 180;

/// How many slices each chart is split into. At 6 hours one slice is one
/// sample; over longer ranges each slice keeps its highest values.
pub const SLICES: usize = 360;

/// The ranges the pages offer, as (key, seconds). The server keeps 7 days.
const RANGES: [(&str, i64); 4] = [
    ("6h", 6 * 3600),
    ("24h", 24 * 3600),
    ("3d", 3 * 86_400),
    ("7d", 7 * 86_400),
];

/// The range asked for, or 24 hours when it isn't one the pages offer.
pub fn range(key: Option<&str>) -> (&'static str, i64) {
    RANGES
        .into_iter()
        .find(|(offered, _)| key == Some(*offered))
        .unwrap_or(RANGES[1])
}

/// The last `seconds` before `now` split into `count` equal slices, oldest first,
/// each summed up by `summarize` from its end time and its samples.
/// A slice with no samples is `None`, so the chart shows a gap.
pub fn slices<Sample, Slice>(
    samples: Vec<Sample>,
    at: fn(&Sample) -> i64,
    now: i64,
    seconds: i64,
    count: usize,
    summarize: impl Fn(i64, &[Sample]) -> Slice,
) -> Vec<Option<Slice>> {
    let start = now - seconds;
    let width = seconds as f64 / count as f64;
    let mut grouped: Vec<Vec<Sample>> = std::iter::repeat_with(Vec::new).take(count).collect();
    for sample in samples {
        let index = (((at(&sample) - start) as f64 / width).floor() as usize).min(count - 1);
        grouped[index].push(sample);
    }

    grouped
        .into_iter()
        .enumerate()
        .map(|(index, samples)| {
            let end = (start as f64 + (index + 1) as f64 * width).round() as i64;
            (!samples.is_empty()).then(|| summarize(end, &samples))
        })
        .collect()
}
