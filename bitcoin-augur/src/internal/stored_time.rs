use jiff::Timestamp;
use serde::Serializer;

/// Writes a time with 0, 3, 6 or 9 decimals of a second, as few as it needs. Stored snapshots have
/// had this format since the first version, and other programs may read them.
pub(crate) fn serialize<S: Serializer>(time: &Timestamp, serializer: S) -> Result<S::Ok, S::Error> {
    let decimals = match time.subsec_nanosecond() {
        0 => 0,
        nanos if nanos % 1_000_000 == 0 => 3,
        nanos if nanos % 1_000 == 0 => 6,
        _ => 9,
    };
    serializer.collect_str(&format_args!("{time:.decimals$}"))
}

#[cfg(test)]
mod tests {
    use crate::MempoolSnapshot;

    #[test]
    fn times_are_stored_with_0_3_6_or_9_decimals() {
        for (time, stored) in [
            ("2026-06-15T12:00:00Z", "2026-06-15T12:00:00Z"),
            ("2026-06-15T12:00:00.12Z", "2026-06-15T12:00:00.120Z"),
            ("2026-06-15T12:00:00.0123Z", "2026-06-15T12:00:00.012300Z"),
            (
                "2026-06-15T12:00:00.0000001Z",
                "2026-06-15T12:00:00.000000100Z",
            ),
        ] {
            let snapshot = MempoolSnapshot::empty(1, time.parse().unwrap());
            let json = serde_json::to_value(snapshot).unwrap();
            assert_eq!(json["timestamp"], stored);
        }
    }
}
