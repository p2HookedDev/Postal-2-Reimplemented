use super::*;

#[test]
fn every_variant_round_trips_through_from_byte() {
    for &fluid in FluidType::ALL {
        assert_eq!(FluidType::from_byte(fluid as u8), Some(fluid));
    }
    for &style in ERenderStyle::ALL {
        assert_eq!(ERenderStyle::from_byte(style as u8), Some(style));
    }
}
