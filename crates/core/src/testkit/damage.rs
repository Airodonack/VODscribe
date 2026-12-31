//! MPEG-TS and FLV files as a cut, a track that starts late or damage leaves
//! them, from the bytes of whole ones a real ffmpeg wrote: for tests of what
//! the real one makes of them.

/// The packets of the picture and of the sound, as ffmpeg numbers them.
pub const PICTURE: u16 = 0x100;
pub const SOUND: u16 = 0x101;

/// Where ffmpeg starts an MPEG-TS file's times, in seconds.
const TS_START: f64 = 1.4;

/// An MPEG-TS file's `whole` without the packets of its picture and its
/// sound that `gone` picks, by whose they are and the seconds into the file.
pub fn ts_without(whole: &[u8], gone: impl Fn(u16, f64) -> bool) -> Vec<u8> {
    let mut left = Vec::with_capacity(whole.len());
    let mut times = [0.0; 2];
    for packet in whole.as_chunks::<188>().0 {
        let of = stream(packet);
        if matches!(of, PICTURE | SOUND) {
            let time = &mut times[(of - PICTURE) as usize];
            if let Some(at) = time_at(packet) {
                *time = seconds(&packet[at..]);
            }
            if gone(of, *time) {
                continue;
            }
        }
        left.extend_from_slice(packet);
    }
    left
}

/// An MPEG-TS file's `whole` with one time in its sound wrong: the first at
/// or after `at` seconds, `by` seconds further on.
pub fn ts_with_a_wrong_time(whole: &[u8], at: f64, by: f64) -> Vec<u8> {
    ts_wrong(whole, SOUND, at, by)
}

/// The same in its picture.
pub fn ts_with_a_wrong_picture_time(whole: &[u8], at: f64, by: f64) -> Vec<u8> {
    ts_wrong(whole, PICTURE, at, by)
}

fn ts_wrong(whole: &[u8], of: u16, at: f64, by: f64) -> Vec<u8> {
    let mut damaged = whole.to_vec();
    for packet in damaged.as_chunks_mut::<188>().0 {
        if stream(packet) != of {
            continue;
        }
        let Some(place) = time_at(packet) else { continue };
        let time = seconds(&packet[place..]);
        if time >= at {
            set_seconds(&mut packet[place..], time + by);
            return damaged;
        }
    }
    panic!("nothing at {at} s");
}

/// An FLV file's `whole` with one time in its sound wrong, the same way.
pub fn flv_with_a_wrong_time(whole: &[u8], at: f64, by: f64) -> Vec<u8> {
    let mut damaged = whole.to_vec();
    // After the file's header, tags: a byte for what it is (8, sound), three
    // for its length, three for its time in milliseconds, four more, what it
    // holds, and four for its length again.
    let three = |bytes: &[u8]| u32::from_be_bytes([0, bytes[0], bytes[1], bytes[2]]);
    let mut tag = 13;
    while tag < damaged.len() {
        let time = three(&damaged[tag + 4..]) as f64 / 1000.0;
        if damaged[tag] == 8 && time >= at {
            let wrong = ((time + by) * 1000.0).round() as u32;
            damaged[tag + 4..tag + 7].copy_from_slice(&wrong.to_be_bytes()[1..]);
            return damaged;
        }
        tag += 15 + three(&damaged[tag + 1..]) as usize;
    }
    panic!("no sound at {at} s");
}

/// Whose an MPEG-TS packet is.
fn stream(packet: &[u8; 188]) -> u16 {
    u16::from_be_bytes([packet[1] & 0x1f, packet[2]])
}

/// Where in an MPEG-TS packet its time is, if one starts in it that has one:
/// five bytes, after the header of what it holds.
fn time_at(packet: &[u8; 188]) -> Option<usize> {
    let held = 4 + if packet[3] & 0x20 != 0 { 1 + packet[4] as usize } else { 0 };
    let header = packet.get(held..held + 14)?;
    (packet[1] & 0x40 != 0 && header.starts_with(&[0, 0, 1]) && header[7] & 0x80 != 0).then_some(held + 9)
}

/// The time in `b`, 33 bits of 90,000ths of a second with a mark after the
/// third, the eighteenth and the last.
fn seconds(b: &[u8]) -> f64 {
    let [a, b, c, d, e] = [b[0], b[1], b[2], b[3], b[4]].map(u64::from);
    let ticks = (((a >> 1) & 7) << 30) | (b << 22) | ((c >> 1) << 15) | (d << 7) | (e >> 1);
    ticks as f64 / 90_000.0 - TS_START
}

fn set_seconds(b: &mut [u8], seconds: f64) {
    let ticks = ((seconds + TS_START) * 90_000.0).round() as u64;
    b[0] = (b[0] & 0xf1) | (((ticks >> 30) & 7) << 1) as u8;
    b[1] = (ticks >> 22) as u8;
    b[2] = (((ticks >> 15) & 0x7f) << 1) as u8 | 1;
    b[3] = (ticks >> 7) as u8;
    b[4] = ((ticks & 0x7f) << 1) as u8 | 1;
}
