p2_math::retail_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum FluidType or None {
        Gas = 1,
        Urine = 2,
        Blood = 3,
        Puke = 4,
        BloodyPuke = 5,
        Gonorrhea = 6,
        BloodyUrine = 7,
        Napalm = 8,
    }
}

p2_math::retail_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ERenderStyle or None {
        None = 0,
        Normal = 1,
        Masked = 2,
        Translucent = 3,
        Modulated = 4,
        Alpha = 5,
        Particle = 6,
    }
}

#[cfg(test)]
mod tests {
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
}
