use super::*;

#[test]
fn a_second_holds_the_average_and_the_most_a_frame() {
    let _ = take();
    add(Stat::MoverCasts, 2);
    close_frame();
    add(Stat::MoverCasts, 6);
    close_frame();
    let (frames, stats) = take();
    let casts = stats.iter().find(|(stat, ..)| *stat == Stat::MoverCasts).map(|&(_, average, most)| (average, most));
    assert_eq!((frames, casts), (2, Some((4.0, 6))));
    assert_eq!(Stat::ALL.map(stat_index), std::array::from_fn(|at| at));
}
