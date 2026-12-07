use super::*;

fn pixels(width: u32, height: u32, each: [u8; 4]) -> Pixels {
    Pixels {
        width,
        height,
        rgba: each.repeat((width * height) as usize),
    }
}

/// Channel values within one step of each other: the sums are done in
/// floating point and rounded.
fn near(got: &[u8], want: [u8; 4]) -> bool {
    got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 1)
}

const GREY: [f32; 3] = [0.5, 0.5, 0.5];
const BLACK: [f32; 3] = [0.0, 0.0, 0.0];
const WHITE: [f32; 3] = [1.0, 1.0, 1.0];

#[test]
fn colour_bytes_and_linear_light_convert_both_ways() {
    assert_eq!(to_linear(0), 0.0);
    assert_eq!(to_linear(255), 1.0);
    assert!((to_linear(188) - 0.5).abs() < 0.005);
    assert_eq!(to_srgb(0.5), 188);
    assert_eq!(to_srgb(-1.0), 0);
    assert_eq!(to_srgb(7.0), 255);
    for v in [0u8, 1, 12, 77, 128, 200, 255] {
        assert_eq!(to_srgb(to_linear(v)), v);
    }
}

#[test]
fn where_the_mask_is_empty_the_colour_is_left_alone() {
    let mut d = pixels(2, 2, [200, 100, 50, 9]);
    tint(&mut d, &pixels(2, 2, [0, 0, 0, 255]), [GREY, GREY, GREY]);
    assert!(
        near(&d.rgba[..4], [200, 100, 50, 255]),
        "{:?}",
        &d.rgba[..4]
    );
}

/// A full red mask takes the first colour: white at half light is 188.
#[test]
fn each_mask_channel_brings_in_its_own_colour() {
    let mut d = pixels(1, 1, [255, 255, 255, 255]);
    tint(
        &mut d,
        &pixels(1, 1, [255, 0, 0, 255]),
        [GREY, BLACK, WHITE],
    );
    assert!(near(&d.rgba, [188, 188, 188, 255]), "{:?}", d.rgba);
    let mut d = pixels(1, 1, [255, 255, 255, 255]);
    tint(
        &mut d,
        &pixels(1, 1, [0, 255, 0, 255]),
        [GREY, BLACK, WHITE],
    );
    assert!(near(&d.rgba, [0, 0, 0, 255]), "{:?}", d.rgba);
    let mut d = pixels(1, 1, [90, 90, 90, 255]);
    tint(
        &mut d,
        &pixels(1, 1, [0, 0, 255, 255]),
        [GREY, BLACK, WHITE],
    );
    assert!(near(&d.rgba, [90, 90, 90, 255]), "{:?}", d.rgba);
}

/// Two full channels share the pixel: black and white average to grey.
#[test]
fn overlapping_mask_channels_average_their_colours() {
    let mut d = pixels(1, 1, [255, 255, 255, 255]);
    tint(
        &mut d,
        &pixels(1, 1, [0, 255, 255, 255]),
        [GREY, BLACK, WHITE],
    );
    assert!(near(&d.rgba, [188, 188, 188, 255]), "{:?}", d.rgba);
}

/// Half a mask of black on white: half the light is kept, 187.
#[test]
fn a_faint_mask_tints_faintly() {
    let mut d = pixels(1, 1, [255, 255, 255, 255]);
    tint(
        &mut d,
        &pixels(1, 1, [128, 0, 0, 255]),
        [BLACK, BLACK, BLACK],
    );
    assert!(near(&d.rgba, [187, 187, 187, 255]), "{:?}", d.rgba);
}

#[test]
fn a_mask_of_another_size_is_stretched_over_the_texture() {
    let mut d = pixels(4, 2, [255, 255, 255, 255]);
    let mut mask = pixels(2, 1, [0, 0, 0, 255]);
    mask.rgba[4] = 255; // the right half is fully the first colour
    tint(&mut d, &mask, [BLACK, BLACK, BLACK]);
    let px: Vec<u8> = d.rgba.chunks(4).map(|p| p[0]).collect();
    assert_eq!(px, [255, 255, 0, 0, 255, 255, 0, 0]);
}

/// The iris takes the eye colour at its strongest channel; the white
/// of the eye stays.
#[test]
fn an_eye_is_tinted_through_its_iris_mask() {
    let mut d = pixels(2, 1, [124, 124, 124, 255]);
    let mut mask = pixels(2, 1, [0, 0, 0, 255]);
    mask.rgba[4] = 255;
    eye(&mut d, &mask, [0.5, 0.25, 0.0]);
    assert!(
        near(&d.rgba[..4], [124, 124, 124, 255]),
        "{:?}",
        &d.rgba[..4]
    );
    assert!(near(&d.rgba[4..], [154, 112, 0, 255]), "{:?}", &d.rgba[4..]);
}

#[test]
fn lashes_are_one_colour_shaped_by_the_textures_alpha() {
    let mut d = pixels(2, 1, [10, 20, 30, 128]);
    d.rgba[7] = 0;
    lash(&mut d, [0.5, 0.0, 1.0]);
    assert_eq!(d.rgba, [188, 0, 255, 128, 188, 0, 255, 0]);
}

/// A lash texture without an alpha channel carries the shape as brightness.
#[test]
fn an_opaque_lash_texture_is_shaped_by_its_brightness() {
    let mut d = pixels(1, 1, [60, 60, 60, 255]);
    lash(&mut d, WHITE);
    assert_eq!(d.rgba, [255, 255, 255, 60]);
}

/// The texture shades the strands; the parameter is their colour.  The
/// brightest strand shows the colour in full.
#[test]
fn hair_takes_its_colour_from_the_parameter_and_shading_from_the_texture() {
    let mut d = pixels(2, 1, [188, 188, 188, 200]);
    d.rgba[..4].copy_from_slice(&[255, 255, 255, 40]);
    hair(&mut d, [0.5, 0.0, 1.0]);
    assert!(near(&d.rgba[..4], [188, 0, 255, 40]), "{:?}", &d.rgba[..4]);
    assert!(near(&d.rgba[4..], [137, 0, 188, 200]), "{:?}", &d.rgba[4..]);
}

#[test]
fn a_black_hair_texture_does_not_divide_by_nothing() {
    let mut d = pixels(1, 1, [0, 0, 0, 255]);
    hair(&mut d, WHITE);
    assert_eq!(d.rgba, [0, 0, 0, 255]);
}
