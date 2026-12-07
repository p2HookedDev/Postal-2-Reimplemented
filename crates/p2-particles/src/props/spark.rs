use super::{PropertyValue, Range};

const MIN_SEGMENTS: f32 = 2.0;

const MAX_SEGMENTS: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SparkProperties {
    pub line_segments_range: Range,
    pub time_before_visible_range: Range,
    pub time_between_segments_range: Range,
}

impl Default for SparkProperties {
    fn default() -> Self {
        Self {
            line_segments_range: Range::new(5.0, 5.0),
            time_before_visible_range: Range::new(0.0, 0.0),
            time_between_segments_range: Range::new(0.0, 0.0),
        }
    }
}

impl SparkProperties {
    pub(crate) fn from_lookup(lookup: impl Fn(&str) -> Option<PropertyValue>) -> Self {
        let mut s = Self::default();
        let range = PropertyValue::range;
        read!(lookup, "LineSegmentsRange", s.line_segments_range, range);
        read!(lookup, "TimeBeforeVisibleRange", s.time_before_visible_range, range);
        read!(lookup, "TimeBetweenSegmentsRange", s.time_between_segments_range, range);
        s
    }

    /// Only the range's maximum counts.
    pub fn segments(&self) -> usize {
        usize::try_from(self.line_segments_range.max.max(MIN_SEGMENTS) as i32).unwrap_or(0).min(MAX_SEGMENTS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_read_and_segments_take_the_maximum_but_at_least_two() {
        let range = |min: f32, max: f32| PropertyValue::Struct(vec![PropertyValue::Float(min), PropertyValue::Float(max)]);
        let lookup = |name: &str| match name {
            "LineSegmentsRange" => Some(range(1.0, 7.9)),
            "TimeBeforeVisibleRange" => Some(range(0.5, 0.5)),
            "TimeBetweenSegmentsRange" => Some(range(0.1, 0.2)),
            _ => None,
        };
        let spark = SparkProperties::from_lookup(lookup);
        assert_eq!(spark.time_before_visible_range, Range::new(0.5, 0.5));
        assert_eq!(spark.time_between_segments_range, Range::new(0.1, 0.2));
        assert_eq!(spark.segments(), 7);
        assert_eq!(SparkProperties::default().segments(), 5);
        assert_eq!(SparkProperties { line_segments_range: Range::new(9.0, 1.0), ..SparkProperties::default() }.segments(), 2);
    }
}
