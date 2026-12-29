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
