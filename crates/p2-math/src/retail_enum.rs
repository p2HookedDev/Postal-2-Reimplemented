/// `or None` makes `from_byte` return `Option<Self>`; `or Self::Variant` reads unknown bytes as that variant.
#[macro_export]
macro_rules! retail_enum {
    (@enum $(#[$meta:meta])* $vis:vis $name:ident { $($(#[$variant_meta:meta])* $variant:ident = $value:literal),+ }) => {
        $(#[$meta])*
        #[repr(u8)]
        $vis enum $name {
            $($(#[$variant_meta])* $variant = $value,)+
        }

        impl $name {
            #[allow(dead_code, reason = "every retail enum gets the table; not every crate walks it")]
            $vis const ALL: &'static [Self] = &[$(Self::$variant),+];
        }
    };
    ($(#[$meta:meta])* $vis:vis enum $name:ident or None { $($(#[$variant_meta:meta])* $variant:ident = $value:literal),+ $(,)? }) => {
        $crate::retail_enum!(@enum $(#[$meta])* $vis $name { $($(#[$variant_meta])* $variant = $value),+ });

        impl $name {
            $vis fn from_byte(byte: u8) -> Option<Self> {
                match byte {
                    $($value => Some(Self::$variant),)+
                    _ => None,
                }
            }
        }
    };
    ($(#[$meta:meta])* $vis:vis enum $name:ident or Self::$fallback:ident { $($(#[$variant_meta:meta])* $variant:ident = $value:literal),+ $(,)? }) => {
        $crate::retail_enum!(@enum $(#[$meta])* $vis $name { $($(#[$variant_meta])* $variant = $value),+ });

        impl $name {
            $vis fn from_byte(byte: u8) -> Self {
                match byte {
                    $($value => Self::$variant,)+
                    _ => Self::$fallback,
                }
            }
        }
    };
}
