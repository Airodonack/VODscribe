//! The size a frame too large for a texture is decoded at, and the colours
//! the CPU makes of a frame's YUV. The sound at each speed is
//! tests/decoding.rs's; the GPU's colours are compose/tests.rs's.

use super::*;

/// A frame larger than `MAX_SIDE` is scaled down keeping its shape, both
/// sides even; one within it is as it is (decode.rs `within`: "scaled down,
/// keeping its shape, so neither side is over `max` (and both are even, for
/// ffmpeg's scaler); as it is if neither is"). tests/frames.rs
/// `an_oversized_video_plays_scaled_down` plays one.
#[test]
fn frames_too_large_are_scaled_down_keeping_their_shape() {
    assert_eq!(within(1920, 1080, MAX_SIDE), (1920, 1080));
    assert_eq!(within(4096, 2160, MAX_SIDE), (4096, 2160));
    assert_eq!(within(11520, 5760, MAX_SIDE), (4096, 2048));
    assert_eq!(within(1080, 9000, MAX_SIDE), (492, 4096));
    assert_eq!(within(100_000, 1, MAX_SIDE), (4096, 2));
}

/// The CPU turns each matrix and range of YUV into the colours meant, in
/// either layout (decode.rs `Frame::to_rgb`: "The picture as RGB, laid out
/// as `layout` says ... For what can't take YUV: the page's copy of the
/// frame ... and the screens that draw without a GPU").
#[test]
fn the_cpu_turns_yuv_into_the_colours_meant() {
    const BT709: Colour = Colour { matrix: Matrix::Bt709, full_range: false };
    const JPEG: Colour = Colour { matrix: Matrix::Bt601, full_range: true };
    // Each matrix and range's red, green, blue, white and black.
    let cases = [
        (BT709, [63, 102, 240], [255, 0, 0]),
        (BT709, [173, 42, 26], [0, 255, 0]),
        (BT709, [32, 240, 118], [0, 0, 255]),
        (BT709, [235, 128, 128], [255, 255, 255]),
        (BT709, [16, 128, 128], [0, 0, 0]),
        (Colour::UNTAGGED, [81, 90, 240], [255, 0, 0]),
        (Colour::UNTAGGED, [145, 54, 34], [0, 255, 0]),
        (Colour::UNTAGGED, [41, 240, 110], [0, 0, 255]),
        (JPEG, [76, 85, 255], [255, 0, 0]),
        (JPEG, [150, 44, 21], [0, 255, 0]),
        (JPEG, [255, 128, 128], [255, 255, 255]),
        (JPEG, [0, 128, 128], [0, 0, 0]),
    ];
    for (colour, [y, u, v], want) in cases {
        // Two by two pixels of the one colour.
        let frame = Frame { id: 0, pts: 0.0, width: 2, height: 2, yuv: vec![y, y, y, y, u, v], colour };
        let mut rgb = Vec::new();
        frame.to_rgb(Layout::Rgb, &mut rgb);
        let near = rgb[..3].iter().zip(want).all(|(&got, want): (&u8, i32)| (got as i32 - want).abs() <= 2);
        assert!(near, "{colour:?} {:?}: {:?}, not {want:?}", [y, u, v], &rgb[..3]);
        let mut bgrx = Vec::new();
        frame.to_rgb(Layout::Bgrx, &mut bgrx);
        assert_eq!([bgrx[2], bgrx[1], bgrx[0]], [rgb[0], rgb[1], rgb[2]], "the same, laid out the other way");
    }
}
