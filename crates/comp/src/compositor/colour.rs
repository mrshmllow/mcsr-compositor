use rgb::{ColorComponentMap as _, Rgba};

pub(crate) fn premultiply(colour: Rgba<u8>) -> Rgba<u8> {
    let a = u16::from(colour.a);

    colour.map_colors(|c| u8::try_from(u16::from(c) * a / 255).expect("at most u8::MAX"))
}

// replicate u8 across u32
pub(crate) fn widen_colour(colour: Rgba<u8>) -> Rgba<u32> {
    colour
        .map_colors(|x| u32::from(x) * 0x0101_0101)
        .map_alpha(|a| u32::from(a) * 0x0101_0101)
}
