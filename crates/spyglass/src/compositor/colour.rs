use rgb::{ColorComponentMap as _, Rgba};

pub fn premultiply(colour: Rgba<u8>) -> Rgba<u8> {
    let a = u16::from(colour.a);

    colour.map_colors(|c| u8::try_from(u16::from(c) * a / 255).expect("at most u8::MAX"))
}
