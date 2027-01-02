//! The specs of Ogg files of several streams (`joined.rs`): what its pages
//! say, with pages made here, and the reads, with the real ffmpeg; those skip
//! where it isn't installed.

use std::io::Cursor;

use super::*;
use crate::testkit::real;
use crate::testkit::tools::{Fake, Gate, fake};

/// A tone of a tenth of a second at each odd second of a stream.
const BEEPS: &str = "0.5*sin(2*PI*880*t)*between(mod(t\\,2)\\,1\\,1.1)";

/// Streams of `lens` seconds, each at its sample rate, made with `encoder`,
/// and their bytes.
fn streams(ffmpeg: &Path, encoder: &str, lens: &[(u32, u32)]) -> Vec<Vec<u8>> {
    let made = lens.iter().map(|(seconds, rate)| {
        let sound = format!("aevalsrc={BEEPS}:d={seconds}:s={rate}");
        let mut cmd = Command::new(ffmpeg);
        cmd.args(["-v", "error", "-f", "lavfi", "-i", &sound, "-c:a", encoder, "-f", "ogg", "pipe:1"]);
        let out = cmd.stdin(Stdio::null()).output().unwrap();
        assert!(out.status.success(), "{encoder}: {}", String::from_utf8_lossy(&out.stderr));
        out.stdout
    });
    made.collect()
}

fn found(path: &Path) -> Arc<Vec<Link>> {
    links(&real::ffmpeg().unwrap(), path, Duration::MAX, &AtomicBool::new(false)).unwrap().expect("its streams")
}

/// What `path` sounds like from `from` to `to`, as it's transcribed.
fn decoded(ffmpeg: &Path, path: &Path, from: f64, to: Option<f64>) -> Vec<f32> {
    let mut all = Vec::new();
    crate::audio::decode(ffmpeg, path, from, to, &AtomicBool::new(false), |s| {
        all.extend_from_slice(s);
        Ok(())
    })
    .unwrap();
    all
}

/// When each beep in `sound`, which began at `from`, starts.
fn beeps(sound: &[f32], from: f64) -> Vec<f64> {
    let (mut starts, mut quiet) = (Vec::new(), usize::MAX);
    for (i, sample) in sound.iter().enumerate() {
        if sample.abs() > 0.1 {
            if quiet > 3000 {
                starts.push(from + i as f64 / crate::audio::SAMPLE_RATE as f64);
            }
            quiet = 0;
        } else {
            quiet = quiet.saturating_add(1);
        }
    }
    starts
}

/// The beeps of a file of streams that long, from `from` to `to`.
fn expected(lens: &[(u32, u32)], from: f64, to: f64) -> Vec<f64> {
    let (mut all, mut at) = (Vec::new(), 0.0);
    for (seconds, _) in lens {
        all.extend((0..seconds / 2).map(|n| at + f64::from(n) * 2.0 + 1.0));
        at += f64::from(*seconds);
    }
    all.into_iter().filter(|t| (from..to).contains(t)).collect()
}

/// How near a beep is to its place. (Where a Vorbis stream's blocks change
/// size, as at a beep, ffmpeg's times are some milliseconds off in any file.)
const NEAR: f64 = 0.02;

#[track_caller]
fn same(got: &[f64], want: &[f64], what: &str) {
    let close = got.len() == want.len() && got.iter().zip(want).all(|(a, b)| (a - b).abs() < NEAR);
    assert!(close, "{what}: beeps at {got:.3?}, not {want:.3?}");
}

const ENCODERS: [&str; 3] = ["libvorbis", "libopus", "flac"];
/// Songs at rates of their own. (Opus is always 48 kHz.)
const SONGS: [(u32, u32); 3] = [(6, 48_000), (20, 24_000), (8, 48_000)];

/// Every read of a joined Ogg places a moment the same (joined.rs: "Every read
/// goes by that one clock"): from its start, from partway in, a clip and an
/// edit's piece, its streams at different sample rates too. A stretch is as
/// long as was asked for.
#[test]
fn every_read_of_a_joined_ogg_places_a_moment_the_same() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("joined-one-clock");
    for encoder in ENCODERS {
        let path = dir.join(format!("{encoder}.ogg"));
        std::fs::write(&path, streams(&ffmpeg, encoder, &SONGS).concat()).unwrap();
        let length = local::length(&ffmpeg, &path).unwrap();
        assert!((length - 34.0).abs() < 0.001, "{encoder}: {length} s of 34");
        let whole = decoded(&ffmpeg, &path, 0.0, None);
        assert_eq!(whole.len(), 34 * crate::audio::SAMPLE_RATE, "{encoder}");
        same(&beeps(&whole, 0.0), &expected(&SONGS, 0.0, 34.0), encoder);
        for (from, to) in [(4.0, 10.0), (20.0, 30.0), (28.0, 34.0), (2.5, 32.5)] {
            let what = format!("{encoder}, {from}-{to}");
            let part = decoded(&ffmpeg, &path, from, Some(to));
            assert_eq!(part.len(), ((to - from) * crate::audio::SAMPLE_RATE as f64) as usize, "{what}");
            same(&beeps(&part, from), &expected(&SONGS, from, to), &what);
            let (never, encoding) = (AtomicBool::new(false), Default::default());
            let clip = dir.join("clip.m4a");
            crate::clips::cut(&ffmpeg, &path, &clip, (from, to), true, encoding, &never, |_| {}).unwrap();
            let piece = crate::render::Piece { source: Some(path.clone()), start: from, end: to };
            let edit = dir.join("edit.m4a");
            crate::render::render(&ffmpeg, &[piece], None, &[], encoding, &edit, &never, |_| {}).unwrap();
            for made in [clip, edit] {
                let heard = beeps(&decoded(&ffmpeg, &made, 0.0, None), from);
                same(&heard, &expected(&SONGS, from, to), &format!("{what}, {}", made.display()));
            }
        }
    }
}

/// It doesn't add up over many songs: after 40 joints a word is where it was
/// transcribed.
#[test]
fn a_moment_after_many_joints_is_where_it_is_from_the_start() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("joined-many");
    for encoder in ENCODERS {
        let path = dir.join(format!("{encoder}.ogg"));
        let songs = streams(&ffmpeg, encoder, &[(3, 48_000), (2, 48_000)]);
        let all: Vec<u8> = (0..40).flat_map(|n| numbered(&songs[n as usize % 2], n)).collect();
        std::fs::write(&path, all).unwrap();
        assert_eq!(found(&path).len(), 40, "{encoder}");
        let whole = beeps(&decoded(&ffmpeg, &path, 0.0, None), 0.0);
        assert_eq!(whole.len(), 40, "{encoder}");
        let late: Vec<f64> = whole.iter().copied().filter(|t| *t > 90.0).collect();
        same(&beeps(&decoded(&ffmpeg, &path, 90.0, None), 90.0), &late, encoder);
        same(&late, &[91.0, 94.0, 96.0, 99.0], encoder);
    }
}

/// The real `ffmpeg`, which notes in the list what it's given to read.
fn noting(ffmpeg: &Path, dir: &Path) -> (Fake, Arc<Mutex<Vec<String>>>) {
    let (ffmpeg, noted) = (ffmpeg.to_path_buf(), Arc::<Mutex<Vec<String>>>::default());
    let notes = noted.clone();
    let fake = fake(dir.join("bin/ffmpeg"), move |run| {
        notes.lock().unwrap().extend(run.after("-i"));
        let out = Command::new(&ffmpeg).args(run.args()).stdin(Stdio::null()).output().unwrap();
        run.err(&String::from_utf8_lossy(&out.stderr));
        run.out_bytes(&out.stdout);
        out.status.code().unwrap_or(1)
    });
    (fake, noted)
}

/// A read from hours in takes no longer than one from the start: what's before
/// its stream isn't read (joined.rs: "one from hours in starts in the stream
/// that's there").
#[test]
fn a_read_from_late_in_a_joined_ogg_begins_in_its_stream() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("joined-late");
    let path = dir.join("radio.ogg");
    let songs = streams(&ffmpeg, "libvorbis", &SONGS);
    std::fs::write(&path, songs.concat()).unwrap();
    let last = (songs[0].len() + songs[1].len()) as u64;
    let (fake, noted) = noting(&ffmpeg, &dir);
    let heard = decoded(fake.path(), &path, 30.0, None);
    assert_eq!(heard.len(), 4 * crate::audio::SAMPLE_RATE);
    let only = input(&path, &(last..last + songs[2].len() as u64));
    assert_eq!(*noted.lock().unwrap(), [only.to_string_lossy()]);
}

/// Each page of an Ogg stream: where it starts and ends in `bytes`.
fn pages(bytes: &[u8]) -> Vec<Range<usize>> {
    let (mut pages, mut at) = (Vec::new(), 0);
    while at < bytes.len() {
        let parts = usize::from(bytes[at + 26]);
        let body: usize = bytes[at + 27..][..parts].iter().map(|n| usize::from(*n)).sum();
        pages.push(at..at + 27 + parts + body);
        at += 27 + parts + body;
    }
    pages
}

/// Makes the checksum of `page` right.
fn summed(page: &mut [u8]) {
    page[22..26].fill(0);
    let sum = page.iter().fold(0u32, |sum, byte| {
        (0..8).fold(sum ^ u32::from(*byte) << 24, |s, _| (s << 1) ^ if s >> 31 == 1 { 0x04c1_1db7 } else { 0 })
    });
    page[22..26].copy_from_slice(&sum.to_le_bytes());
}

/// An Ogg stream with each page changed by `change`, and its checksum right.
fn changed(stream: &[u8], change: impl Fn(&mut [u8])) -> Vec<u8> {
    let mut stream = stream.to_vec();
    for page in pages(&stream) {
        let page = &mut stream[page];
        change(page);
        summed(page);
    }
    stream
}

/// The same stream by another number.
fn numbered(stream: &[u8], number: u32) -> Vec<u8> {
    changed(stream, |page| page[14..18].copy_from_slice(&number.to_le_bytes()))
}

/// A recording begun in the middle of a song, whose pages count from where the
/// song was (`Open::start`: "recorded from partway in"), is as long as what's
/// there, and its reads agree. (Of such a FLAC ffmpeg's times are a block off, a
/// tenth of a second, to the end of that song.)
#[test]
fn a_recording_begun_in_the_middle_of_a_song_counts_from_its_own_start() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("joined-midway");
    for encoder in ENCODERS {
        let path = dir.join(format!("{encoder}.ogg"));
        let mut songs = streams(&ffmpeg, encoder, &SONGS);
        songs[0] = changed(&songs[0], |page| {
            let counts = i64::from_le_bytes(page[6..14].try_into().unwrap());
            if counts > 0 {
                page[6..14].copy_from_slice(&(counts + 48_000 * 600).to_le_bytes());
            }
        });
        std::fs::write(&path, songs.concat()).unwrap();
        let first = found(&path)[0].to;
        assert!((first - 6.0).abs() < 0.001, "{encoder}: {first} s of 6");
        let whole = beeps(&decoded(&ffmpeg, &path, 0.0, None), 0.0);
        for from in [2.0_f64, 10.0, 27.0] {
            let from = if encoder == "flac" { from.max(6.5) } else { from };
            let here: Vec<f64> = whole.iter().copied().filter(|t| *t > from).collect();
            same(&beeps(&decoded(&ffmpeg, &path, from, None), from), &here, &format!("{encoder} from {from}"));
        }
    }
}

/// How long ffmpeg finds the sound of `stream` alone, decoding it.
fn alone(ffmpeg: &Path, dir: &Path, stream: &[u8]) -> f64 {
    let path = dir.join("alone.ogg");
    std::fs::write(&path, stream).unwrap();
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-v", "quiet", "-i"]).arg(&path).args(["-f", "s16le", "-ac", "1", "-ar", "48000", "pipe:1"]);
    cmd.stdin(Stdio::null()).output().unwrap().stdout.len() as f64 / 96_000.0
}

/// One that begins a few seconds into a song, after its headers, is as long as
/// what's there too, not as what its pages count (`Open::go_on`: "recorded from
/// partway in has the numbers from there on").
#[test]
fn a_recording_begun_seconds_into_a_song_is_as_long_as_the_rest_of_it() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("joined-seconds-in");
    for encoder in ENCODERS {
        let songs = streams(&ffmpeg, encoder, &SONGS);
        let song = &songs[1];
        let pages = pages(song);
        let sound = pages.iter().position(|page| song[page.clone()][6..14] > [0; 8][..]).unwrap();
        for missed in [1, 2, 5] {
            let rest = [&song[..pages[sound].start], &song[pages[sound + missed].start..]].concat();
            let links = scanned(&[&rest[..], &songs[2]].concat()).unwrap();
            let want = alone(&ffmpeg, &dir, &rest);
            assert!((links[0].to - want).abs() < 0.001, "{encoder}, {missed} missed: {} s of {want}", links[0].to);
        }
    }
}

/// A recorder that lost its connection leaves a song that stops inside a page,
/// with the next one after it (`scan`: "a recorder that lost its connection and
/// went on"). Each song is there, and as long as ffmpeg finds it.
#[test]
fn a_song_broken_off_inside_a_page_loses_none_after_it() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("joined-broken-off");
    for encoder in ENCODERS {
        let songs = streams(&ffmpeg, encoder, &SONGS);
        for cut in [1, 200, 1000] {
            let what = format!("{encoder} cut by {cut}");
            let broken = &songs[0][..songs[0].len() - cut];
            let path = dir.join(format!("{encoder}-{cut}.ogg"));
            std::fs::write(&path, [broken, &songs[1], &songs[2]].concat()).unwrap();
            let first = alone(&ffmpeg, &dir, broken);
            let length = local::length(&ffmpeg, &path).unwrap();
            assert!((length - first - 28.0).abs() < 0.03, "{what}: {length} s of {}", first + 28.0);
            let after: Vec<f64> = expected(&SONGS[1..], 0.0, 28.0).iter().map(|t| t + length - 28.0).collect();
            let heard = beeps(&decoded(&ffmpeg, &path, length - 28.0, None), length - 28.0);
            same(&heard, &after, &what);
        }
    }
}

/// A recording stopped while it was written ends inside a page, and is read by
/// its streams all the same, its last song as long as ffmpeg finds it (`scan`:
/// "stopped while it was written").
#[test]
fn a_recording_stopped_inside_a_page_is_read_up_to_its_last_whole_one() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("joined-stopped");
    for encoder in ENCODERS {
        let songs = streams(&ffmpeg, encoder, &SONGS);
        for cut in [1, 200, 1000] {
            let what = format!("{encoder} cut by {cut}");
            let last = &songs[2][..songs[2].len() - cut];
            let bytes = [&songs[0][..], &songs[1][..], last].concat();
            let links = scanned(&bytes).unwrap_or_else(|| panic!("{what}: not read by its streams"));
            let (got, want) = (links[2].to - links[2].from, alone(&ffmpeg, &dir, last));
            assert!((got - want).abs() < 0.03, "{what}: {got} s of {want}");
            assert_eq!(links[2].from, 26.0, "{what}");
        }
    }
}

/// A song damaged on the way is silent where it can't be read, and what's
/// after it stays in its place (`Reading::read`: "A stream that's damaged is
/// silent where it can't be read").
#[test]
fn what_comes_after_a_damaged_song_stays_in_its_place() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("joined-damaged");
    let path = dir.join("radio.ogg");
    let mut songs = streams(&ffmpeg, "libvorbis", &SONGS);
    // Its headers can't be read, nor any sound of it without them.
    let header = pages(&songs[1])[1].clone();
    songs[1][header.start + 60..header.end].fill(0x55);
    songs[1] = changed(&songs[1], |_| {});
    std::fs::write(&path, songs.concat()).unwrap();
    let whole = beeps(&decoded(&ffmpeg, &path, 0.0, None), 0.0);
    same(&whole, &[1.0, 3.0, 5.0, 27.0, 29.0, 31.0, 33.0], "the whole of it");
}

/// A page: number `n` of stream `stream`, which it begins if `n` is 0, counting
/// up to `counts`, with `packets` in it.
fn page(stream: u32, n: u32, counts: i64, packets: &[&[u8]]) -> Vec<u8> {
    let mut page = b"OggS\0".to_vec();
    page.push(if n == 0 { 2 } else { 0 });
    page.extend(counts.to_le_bytes());
    page.extend(stream.to_le_bytes());
    page.extend(n.to_le_bytes());
    page.extend([0; 4]);
    page.push(packets.len() as u8);
    page.extend(packets.iter().map(|packet| u8::try_from(packet.len()).unwrap()));
    page.extend(packets.concat());
    summed(&mut page);
    page
}

/// An Opus stream's first packet; no sound of it is left out.
const OPUS: &[u8] = b"OpusHead\x01\x01\0\0\x80\xbb\0\0\0\0\0";
/// 20 ms of Opus: 960 samples.
const SOUND: &[u8] = &[0x98, 0];

/// An Opus stream of `pages` pages after its headers, a second in each.
fn opus(stream: u32, pages: u32) -> Vec<u8> {
    let mut all = [page(stream, 0, 0, &[OPUS]), page(stream, 1, 0, &[b"OpusTags"])].concat();
    for n in 1..=pages {
        all.extend(page(stream, n + 1, i64::from(n) * 48_000, &[SOUND; 50]));
    }
    all
}

/// The first packet of a Speex stream of `rate` samples a second, `frames` of
/// `frame` samples in each packet.
fn speex(rate: u32, frame: u32, frames: u32) -> Vec<u8> {
    let mut head = b"Speex   1.2".to_vec();
    head.resize(80, 0);
    for (at, value) in [(28, 1), (32, 80), (36, rate), (48, 1), (56, frame), (64, frames)] {
        head[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    head
}

/// A stream begun by `head`, then a packet of headers and one page with
/// `packets` of `packet`, counting up to `counts`.
fn stream(number: u32, head: &[u8], counts: i64, packet: &[u8], packets: usize) -> Vec<u8> {
    let pages = [page(number, 0, 0, &[head]), page(number, 1, 0, &[b"x"])];
    [pages.concat(), page(number, 2, counts, &vec![packet; packets])].concat()
}

/// What `scan` finds, which has to be streams that could be: in order, each
/// longer than nothing, and nothing between two or after the last but part of
/// a page that broke off.
#[track_caller]
fn scanned(bytes: &[u8]) -> Option<Vec<Link>> {
    let links = scan(Cursor::new(bytes)).unwrap()?;
    let (mut time, mut at) = (0.0, 0);
    for link in &links {
        assert!(link.from == time && link.to > time && link.to <= MOST_SECONDS, "{links:?}");
        assert!(link.bytes.start < link.bytes.end, "{links:?}");
        assert!(link.bytes.start >= at && link.bytes.start - at < PAGE as u64, "{links:?}");
        (time, at) = (link.to, link.bytes.end);
    }
    assert!(links.len() > 1 && links[0].bytes.start == 0, "{links:?}");
    assert!(at <= bytes.len() as u64 && bytes.len() as u64 - at < PAGE as u64, "{links:?}");
    Some(links)
}

/// A file that isn't all as it should be isn't read by its streams (joined.rs
/// `scan`: "Anything else is None").
#[test]
fn a_file_that_is_not_all_as_it_should_be_is_left_to_be_read_from_its_start() {
    let (one, two) = (opus(1, 3), opus(2, 3));
    let found = scanned(&[&one[..], &two].concat()).unwrap();
    assert_eq!(found.iter().map(|link| link.to).collect::<Vec<_>>(), [3.0, 6.0]);
    let pages = |stream: &[u8]| pages(stream).into_iter().map(|page| stream[page].to_vec()).collect::<Vec<_>>();
    let (a, b) = (pages(&one), pages(&two));
    let with = |n: usize, page: Vec<u8>| {
        let mut b = b.clone();
        b[n] = page;
        [one.clone(), b.concat()].concat()
    };
    let sound = |counts, packets: usize| with(3, page(2, 3, counts, &vec![SOUND; packets]));
    let header = |head: &[u8]| with(0, page(2, 0, 0, &[head]));
    let (both, no) = ([&one[..], &two].concat(), &[][..]);
    for (what, bytes) in [
        ("one stream", one.clone()),
        ("no page", vec![b'O'; 500]),
        ("something before the first page", [b"x", &both[..]].concat()),
        ("something between two pages", [&one[..], b"xyz", &two].concat()),
        ("something after the last page", [&both[..], b"x"].concat()),
        ("the same number twice", [&one[..], &opus(1, 2)].concat()),
        ("the first's number again at its end", [&both[..], &one].concat()),
        ("two streams at once", [&a[0], &b[0], &a[1], &b[1], &a[2], &b[2]].map(|p| &p[..]).concat()),
        ("one that goes on in the next", [&both[..], &page(1, 5, 4 * 48_000, &[SOUND; 50])].concat()),
        ("a page missing", [&one[..], &b[0], &b[1], &b[2], &b[4]].concat()),
        ("a page twice", [&one[..], &b[0], &b[1], &b[2], &b[2], &b[3], &b[4]].concat()),
        ("two pages the other way round", [&one[..], &b[0], &b[1], &b[3], &b[2], &b[4]].concat()),
        ("headers alone", [&one[..], &b[0], &b[1]].concat()),
        ("beginning with less than it holds", with(2, page(2, 2, 47_000, &[SOUND; 50]))),
        ("counting less than before", sound(1, 50)),
        ("counting nothing with sound", sound(0, 50)),
        ("counting below nothing", sound(-2, 50)),
        ("counting the least there is", sound(i64::MIN, 50)),
        ("counting the most there is", sound(i64::MAX, 50)),
        ("counting more than it holds", sound(96_001, 50)),
        ("counting less than it holds before the end", sound(95_999, 50)),
        ("counting up where no packet ends", sound(96_000, 0)),
        ("a packet of nothing", with(3, page(2, 3, 96_000, &[no; 50]))),
        ("a packet of no frames", with(3, page(2, 3, 96_000, &[&[0x9b, 0][..]; 50]))),
        ("a packet longer than one can be", with(3, page(2, 3, 96_000, &[&[0x9b, 63][..]; 50]))),
        ("no channels", header(b"OpusHead\x01\0\0\0\x80\xbb\0\0\0\0\0")),
        ("a picture", header(b"\x80theora\x03\x02\x01")),
        ("a first packet cut short", header(&OPUS[..11])),
        ("a first page of two packets", with(0, page(2, 0, 0, &[OPUS, OPUS]))),
        ("a first page that counts", with(0, page(2, 0, 1, &[OPUS]))),
    ] {
        assert_eq!(scanned(&bytes), None, "{what}");
    }
    // Cut short, it's read up to the second's last whole page with sound, if there is one.
    for n in 0..both.len() {
        let whole = (2..5).filter(|page| n >= one.len() + b[..=*page].concat().len()).count();
        let want = (whole > 0).then(|| vec![3.0, 3.0 + whole as f64]);
        assert_eq!(
            scanned(&both[..n]).map(|links| links.iter().map(|link| link.to).collect::<Vec<_>>()),
            want,
            "cut at {n}"
        );
    }
    // Any byte of it another. (Where that makes the first stream's last page
    // longer, over the second's start, it's as if it broke off there.)
    let last = one.len() - a[4].len();
    for at in 0..both.len() {
        for by in [1, 0x80, 0xff] {
            let mut bytes = both.clone();
            bytes[at] ^= by;
            if let Some(links) = scanned(&bytes) {
                // (And where it makes the file's last page longer than what's left, as if it stopped there.)
                let end = both.len() - b[4].len();
                let stopped = (end + 26..end + HEADER + 50).contains(&at);
                assert!(stopped || (last + 26..last + HEADER + 50).contains(&at), "byte {at} changed by {by:#x}");
                let want = if stopped { [3.0, 5.0] } else { [2.0, 5.0] };
                assert_eq!(links.iter().map(|link| link.to).collect::<Vec<_>>(), want);
            }
        }
    }
}

/// Whatever numbers a file's headers say, its streams are some that could be,
/// or none are found (joined.rs `Kind::of`: "None if the packet … says what no
/// sound is", `MOST_SECONDS`, `MOST_LINKS`). Two of a Speex header's multiplied
/// were more than there's room for, which ended the app as the file was added.
#[test]
fn a_header_made_to_mislead_gives_no_impossible_streams() {
    let one = opus(1, 3);
    let with = |head: &[u8], counts| scanned(&[&one[..], &stream(2, head, counts, &[0; 9], 50)].concat());
    assert_eq!(with(&speex(16_000, 320, 1), 16_000).unwrap()[1].to, 4.0);
    let odd = [0, 1, 255, 256, 4097, 65_536, 0x7fff_ffff, 0x8000_0000, u32::MAX];
    let counts = [1, 16_000, i64::MAX];
    for (a, b) in odd.iter().flat_map(|a| odd.map(|b| (*a, b))) {
        for counts in counts {
            for head in [speex(16_000, a, b), speex(a, 320, b), speex(a, b, 1)] {
                with(&head, counts);
            }
        }
        assert_eq!(with(&speex(16_000, u32::MAX, a), 16_000), None);
        assert_eq!(with(&speex(a, 320, 1), 16_000).is_some(), a == 4097, "a rate of {a}");
    }
    // (joined.rs `Kind::of`: "plays at half its speed".)
    assert_eq!(with(&speex(32_000, 640, 1), 32_000), None, "a Speex of 32 kHz");
    // Each field of a Vorbis and a FLAC header, all of it 0 or the most.
    let vorbis = |rate: u32, blocks| {
        let head = [&b"\x01vorbis\0\0\0\0\x01"[..], &rate.to_le_bytes(), &[0; 12], &[blocks, 1]].concat();
        [page(2, 0, 0, &[&head]), page(2, 1, 0, &[b"\x03", b"\x05"])].concat()
    };
    let flac = |rate: u32, block: u16| {
        let rate = &(rate << 4).to_be_bytes()[1..];
        let block = block.to_be_bytes();
        [&b"\x7fFLAC\x01\0\0\x01fLaC\0\0\0\x22"[..], &block, &block, &[0; 6], rate, &[0; 21]].concat()
    };
    for head in [flac(0, 4096), flac(48_000, 0), flac(1, 1)] {
        assert_eq!(with(&head, 4096), None, "{head:?}");
    }
    assert!(with(&flac(48_000, 4096), 50 * 4096).is_some());
    for blocks in 0..=255 {
        let (least, most) = (blocks & 15, blocks >> 4);
        let sound = page(2, 2, 49 << most >> 1, &[&[2, 0][..]; 50]);
        let links = scanned(&[&one[..], &vorbis(48_000, blocks), &sound].concat());
        assert_eq!(links.is_some(), least >= 6 && least <= most && most <= 13, "blocks of {blocks:#x}");
    }
    assert_eq!(scanned(&[&one[..], &vorbis(0, 0xb8), &page(2, 2, 1024, &[&[2, 0][..]; 2])].concat()), None);
    // More streams, and longer, than are believed.
    let many: Vec<u8> = (0..=MOST_LINKS).flat_map(|n| opus(n as u32, 1)).collect();
    assert_eq!(scanned(&many), None, "more than are believed");
    assert_eq!(scanned(&many[..many.len() - opus(1, 1).len()]).unwrap().len(), MOST_LINKS);
    let head = flac(1000, u16::MAX);
    let mut long = [page(2, 0, 0, &[&head]), page(2, 1, 0, &[b"x"])].concat();
    for n in 1..=220 {
        long.extend(page(2, n + 1, i64::from(n) * 255 * 65_535, &[&b"x"[..]; 255]));
    }
    assert_eq!(scanned(&[&one[..], &long].concat()), None, "longer than is believed");
}

/// Numbers that look random, the same each time.
struct Numbers(u64);

impl Numbers {
    /// One below `most`.
    fn below(&mut self, most: usize) -> usize {
        for (left, by) in [(true, 13), (false, 7), (true, 17)] {
            self.0 ^= if left { self.0 << by } else { self.0 >> by };
        }
        (self.0 % most.max(1) as u64) as usize
    }
}

/// `file`, real streams, changed in one to three places, most with their page's
/// checksum right for it.
fn mutated(file: &[u8], numbers: &mut Numbers) -> Vec<u8> {
    let mut bytes = file.to_vec();
    for _ in 0..1 + numbers.below(3) {
        let pages: Vec<Range<usize>> = {
            let starts = (0..bytes.len()).filter(|at| bytes[*at..].starts_with(MARK));
            starts.map(|at| at..at + page_size(&bytes[at..])).filter(|page| page.end <= bytes.len()).collect()
        };
        // (A stream's first page as often as all the others.)
        let firsts: Vec<_> = pages.iter().filter(|page| bytes[page.start + 5] & 2 != 0).collect();
        let Some(page) = (match numbers.below(2) {
            0 => firsts.get(numbers.below(firsts.len())).copied(),
            _ => pages.get(numbers.below(pages.len())),
        }) else {
            break;
        };
        let (mut page, at) = (page.clone(), numbers.below(bytes.len()));
        let long = [0, 1, 255, 65_535, 1 << 31, u32::MAX, numbers.0 as u32][numbers.below(7)].to_le_bytes();
        let counts = [0, 1, -1, i64::MIN, i64::MAX, numbers.0 as i64, numbers.0 as i64 >> 44][numbers.below(7)];
        match numbers.below(9) {
            0 => bytes[at] = long[0],
            1 => bytes[page.start + numbers.below(HEADER)] = long[0],
            2 => bytes[page.start + 6..][..8].copy_from_slice(&counts.to_le_bytes()),
            3 | 4 if page.len() > 40 => {
                let most = (page.len() - HEADER - 5).min(80);
                bytes[page.start + HEADER + 1 + numbers.below(most)..][..4].copy_from_slice(&long);
            }
            5 => bytes.truncate(at),
            6 => drop(bytes.drain(at..(at + numbers.below(3000)).min(bytes.len()))),
            7 => drop(bytes.drain(page.clone())),
            _ => {
                let twice = bytes[page.clone()].to_vec();
                bytes.splice(page.end..page.end, twice);
            }
        }
        page.end = page.end.min(bytes.len());
        if numbers.below(4) > 0 && page.len() > HEADER {
            summed(&mut bytes[page]);
        }
    }
    bytes
}

/// Whatever becomes of a file, going through it ends, and what it finds are
/// streams that could be (`scan`: "Anyone can send one"): thousands of real
/// ones changed, of each kind, one stream and several.
#[test]
fn a_changed_file_gives_streams_that_could_be_or_none() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let mut numbers = Numbers(0x9e37_79b9_7f4a_7c15);
    let speexes = tools::encoders(&ffmpeg).is_some_and(|encoders| encoders.contains("libspeex"));
    for encoder in ["libvorbis", "libopus", "flac", "libspeex"] {
        let songs = if encoder == "libspeex" && !speexes {
            // (An ffmpeg without its encoder: the pages are as it makes them.)
            [1, 2, 3].map(|n| stream(n, &speex(16_000, 320, 1), 16_000, &[7; 42], 50)).to_vec()
        } else {
            streams(&ffmpeg, encoder, &[(1, 16_000), (1, 8_000), (1, 16_000)])
        };
        let mut found = 0;
        for file in [&songs[0], &songs.concat()] {
            for _ in 0..1500 {
                found += usize::from(scanned(&mutated(file, &mut numbers)).is_some());
            }
        }
        assert!((1..1500).contains(&found), "{encoder}: {found} of 3000 with streams tell nothing");
    }
}

/// A file as `once` knows it.
fn version(path: &str) -> Version {
    (PathBuf::from(path), Some((1, None)))
}

/// A file is read once however many ask for its streams, and the one that
/// gives up ends its own wait alone (joined.rs `once`: "The reading goes on").
#[test]
fn those_who_ask_at_once_wait_for_one_reading() {
    let (gate, reads) = (Gate::new(), Arc::new(std::sync::atomic::AtomicUsize::new(0)));
    let ask = |cancel: &AtomicBool| {
        let (gate, reads) = (gate.clone(), reads.clone());
        once(version("once.ogg"), Duration::MAX, cancel, move || {
            reads.fetch_add(1, Ordering::Relaxed);
            gate.wait();
            Ok(Some(vec![Link { bytes: 0..1, from: 0.0, to: 1.0 }]))
        })
    };
    let given_up = ask(&AtomicBool::new(true));
    assert!(given_up.as_ref().is_err_and(crate::is_canceled), "{given_up:?}");
    std::thread::scope(|s| {
        let asked: Vec<_> = (0..3).map(|_| s.spawn(|| ask(&AtomicBool::new(false)))).collect();
        // (Each has asked by then: those who wait, and the one that gave up.)
        for _ in 0..500 {
            let waiting = match KNOWN.lock().unwrap().get(&version("once.ogg")) {
                Some(Known::Reading(waiting)) => waiting.len(),
                _ => 0,
            };
            if waiting == 4 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        gate.open();
        for asked in asked {
            assert_eq!(asked.join().unwrap().unwrap().unwrap().len(), 1);
        }
    });
    assert!(ask(&AtomicBool::new(false)).unwrap().is_some());
    assert_eq!(reads.load(Ordering::Relaxed), 1, "readings of the file");
}

/// A reading that fails is an error to who waits for it, and isn't kept: the
/// next to ask has the file read again (joined.rs `once`).
#[test]
fn a_reading_that_fails_is_tried_again() {
    let (file, no) = (|| version("fails.ogg"), AtomicBool::new(false));
    let failed = once(file(), Duration::MAX, &no, || Err(ErrorKind::NotFound.into()));
    assert!(failed.is_err(), "{failed:?}");
    let stopped = once(file(), Duration::MAX, &no, || panic!("(of the spec's own making)"));
    assert!(stopped.is_err(), "{stopped:?}");
    assert_eq!(once(file(), Duration::MAX, &no, || Ok(None)).unwrap(), None);
}

/// Finding the streams is waited for only as long as there's time (`links`:
/// "if that takes longer than `limit`").
#[test]
fn finding_the_streams_ends_when_there_is_no_more_time() {
    let gate = Gate::new();
    let held = gate.clone();
    let late = once(version("slow.ogg"), Duration::from_millis(50), &AtomicBool::new(false), move || {
        held.wait();
        Ok(None)
    });
    assert!(late.is_err_and(|e| e.to_string().contains("took too long")), "waited on");
    gate.open();
}

/// With an ffmpeg that can't read a part of a file (`tools::reads_parts`), a
/// joined Ogg is read from its start, not silent: its sound is there, from
/// partway in too, and its length, by counting.
#[test]
fn an_ffmpeg_that_reads_no_parts_reads_a_joined_ogg_from_its_start() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("joined-no-parts");
    let path = dir.join("radio.ogg");
    let songs = [(6, 48_000), (20, 48_000), (8, 48_000)];
    std::fs::write(&path, streams(&ffmpeg, "libvorbis", &songs).concat()).unwrap();
    let without = fake(dir.join("bin/ffmpeg"), move |run| {
        if run.args().iter().any(|arg| arg.starts_with("subfile")) {
            run.err("[error] Protocol not found\n");
            return 1;
        }
        let out = Command::new(&ffmpeg).args(run.args()).stdin(Stdio::null()).output().unwrap();
        run.err(&String::from_utf8_lossy(&out.stderr));
        if run.has("-protocols") {
            run.out(&String::from_utf8_lossy(&out.stdout).replace("subfile", ""));
        } else {
            run.out_bytes(&out.stdout);
        }
        out.status.code().unwrap_or(1)
    });
    let length = local::length(without.path(), &path).unwrap();
    assert!((length - 34.0).abs() < 0.2, "{length} s of 34");
    for from in [0.0, 20.0] {
        let heard = beeps(&decoded(without.path(), &path, from, None), from);
        let want = expected(&songs, from, 34.0);
        let close = heard.len() == want.len() && heard.iter().zip(&want).all(|(a, b)| (a - b).abs() < 0.1);
        assert!(close, "from {from}: beeps at {heard:.3?}, not {want:.3?}");
    }
}
