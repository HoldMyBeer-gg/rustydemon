//! Colouring a texture the way the game's character shaders do, closely
//! enough to look at.
//!
//! Outfits are painted pale and coloured at draw time: a second texture
//! masks up to three regions, and the material gives each region a
//! colour.  Hair and lashes are a shape with one colour.  Eyes are tinted
//! through an iris mask.
//!
//! These are readings of what the shaders do, made by comparing with the
//! game, not their exact sums.  Parameter colours are linear light;
//! texture bytes are sRGB.

#[cfg(test)]
#[path = "shade_tests.rs"]
mod tests;

/// A picture, four bytes a pixel: red, green, blue, alpha.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// An sRGB byte as linear light, 0 to 1.
pub fn to_linear(byte: u8) -> f32 {
    let c = f32::from(byte) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Linear light as an sRGB byte, clamped.
pub fn to_srgb(linear: f32) -> u8 {
    let c = linear.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round() as u8
}

impl Pixels {
    /// The pixel of `self` that lies over pixel `i` of a picture `width`
    /// by `height`: the nearest, when the sizes differ.
    fn over(&self, i: usize, width: u32, height: u32) -> &[u8] {
        let (x, y) = (i as u32 % width, i as u32 / width);
        let mx = (u64::from(x) * u64::from(self.width) / u64::from(width.max(1))) as usize;
        let my = (u64::from(y) * u64::from(self.height) / u64::from(height.max(1))) as usize;
        let at = (my * self.width as usize + mx) * 4;
        self.rgba.get(at..at + 4).unwrap_or(&[0, 0, 0, 0])
    }
}

/// Colour an outfit texture.  Each of the mask's red, green and blue
/// channels brings in one of `colours`; where channels overlap their
/// colours are averaged, and where the mask is empty the texture is left
/// as painted.  The result is opaque.
pub fn tint(diffuse: &mut Pixels, mask: &Pixels, colours: [[f32; 3]; 3]) {
    let (width, height) = (diffuse.width, diffuse.height);
    for (i, px) in diffuse.rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let m = mask.over(i, width, height);
        let weights = [m[0], m[1], m[2]].map(|v| f32::from(v) / 255.0);
        let total: f32 = weights.iter().sum();
        let amount = total.min(1.0);
        for c in 0..3 {
            let mix = (0..3).map(|k| weights[k] * colours[k][c]).sum::<f32>() / total.max(1.0);
            let base = to_linear(px[c]);
            px[c] = to_srgb(base * (1.0 - amount) + base * mix * amount);
        }
        px[3] = 255;
    }
}

/// Colour an eye texture through the red channel of its iris mask.  The
/// colour is used at full strength in its brightest channel.
pub fn eye(diffuse: &mut Pixels, mask: &Pixels, colour: [f32; 3]) {
    let (width, height) = (diffuse.width, diffuse.height);
    let peak = colour.iter().copied().fold(0.0f32, f32::max);
    let colour = colour.map(|c| if peak > 0.0 { c / peak } else { 1.0 });
    for (i, px) in diffuse.rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let iris = f32::from(mask.over(i, width, height)[0]) / 255.0;
        for c in 0..3 {
            let base = to_linear(px[c]);
            px[c] = to_srgb(base * (1.0 - iris) + base * colour[c] * 1.6 * iris);
        }
        px[3] = 255;
    }
}

/// Make a lash texture one colour, keeping its shape.  The shape is the
/// texture's alpha, or its brightness when it has no alpha to speak of.
pub fn lash(diffuse: &mut Pixels, colour: [f32; 3]) {
    let rgb = colour.map(to_srgb);
    let has_alpha = diffuse.rgba.as_chunks::<4>().0.iter().any(|px| px[3] < 252);
    for px in diffuse.rgba.as_chunks_mut::<4>().0 {
        let shape = if has_alpha {
            px[3]
        } else {
            ((u16::from(px[0]) + u16::from(px[1]) + u16::from(px[2])) / 3) as u8
        };
        *px = [rgb[0], rgb[1], rgb[2], shape];
    }
}

/// Colour a hair texture: the texture's brightness shades the strands,
/// its brightest strand showing `colour` in full.  Alpha is kept.
pub fn hair(diffuse: &mut Pixels, colour: [f32; 3]) {
    let light = |px: &[u8; 4]| (to_linear(px[0]) + to_linear(px[1]) + to_linear(px[2])) / 3.0;
    let brightest = diffuse
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(light)
        .fold(0.0f32, f32::max);
    for px in diffuse.rgba.as_chunks_mut::<4>().0 {
        let shade = if brightest > 0.0 {
            light(px) / brightest
        } else {
            0.0
        };
        for c in 0..3 {
            px[c] = to_srgb(colour[c] * shade);
        }
    }
}
