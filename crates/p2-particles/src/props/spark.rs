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

    pub fn segments(&self) -> usize {
        usize::try_from(self.line_segments_range.max.max(MIN_SEGMENTS) as i32).unwrap_or(0).min(MAX_SEGMENTS)
    }
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-particles/props/spark.rs"]
mod tests;
