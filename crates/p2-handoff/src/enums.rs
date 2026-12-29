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
#[path = "../../p2-tests/unit/p2-handoff/enums.rs"]
mod tests;
