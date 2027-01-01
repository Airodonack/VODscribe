//! The clock's own rules, with the sound's count set by the test
//! (`sound::Played::set`): what the time is while paused, while the picture
//! and the sound get going, and at a speed. A player can't be made to hold
//! its sound's count still, so these are said of the clock's state itself;
//! the player's own tests (crates/player/tests) say the rest at its API. And
//! what its API can't tell: what's left of a player once it's closed, and how
//! far the preview decoder has read.

use vodscribe_core::testkit::{Ffmpeg, Gate, Media, TempDir, eventually, media};

use super::*;

/// The clock paused at `at`, its picture ready.
fn paused_at(at: f64) -> State {
    State {
        playing: false,
        at,
        since: Instant::now(),
        epoch: 0,
        ended: false,
        sound: None,
        output: false,
        speed: 1.0,
        ready: true,
        asked: None,
    }
}

/// Paused, the time stands; playing, it follows the sound played out, and
/// never passes the end (clock.rs: "Playing, the time follows the sound as
/// it's played out (`sound`) ... paused, it stands").
#[test]
fn the_time_stands_while_paused_and_follows_the_sound_while_playing() {
    let mut s = paused_at(3.0);
    assert_eq!(s.time(10.0), 3.0);
    s.playing = true;
    let played = Arc::new(sound::Played::default());
    s.sound = Some(Sound { played: played.clone(), rate: 100, live: true });
    assert!(s.running());
    assert_eq!(s.time(10.0), 3.0, "nothing played yet");
    played.set(150);
    assert_eq!(s.time(10.0), 4.5);
    played.set(100_000);
    assert_eq!(s.time(10.0), 10.0, "never past the end");
}

/// After a seek the time stands until the picture has its frame, and where
/// there's a sound output, until the sound plays too; without one it runs
/// by the computer's clock (clock.rs `State::ready`: "until it does, the
/// time stands and the sound waits, so picture and sound start together";
/// `Player::running`: "After play or a seek while playing the time stands
/// until the sound starts").
#[test]
fn a_restart_waits_for_the_picture_and_then_for_the_sound_where_there_is_an_output() {
    let mut s = paused_at(0.0);
    s.playing = true;
    s.restart(2.0);
    assert_eq!(s.epoch, 1);
    std::thread::sleep(Duration::from_millis(5));
    assert_eq!(s.time(10.0), 2.0, "the time stands until the picture has its frame");
    assert!(!s.running());
    // No output: the computer's clock runs once the picture is ready.
    s.ready = true;
    s.since = Instant::now();
    assert!(s.sound.is_none());
    assert!(s.running());
    std::thread::sleep(Duration::from_millis(5));
    assert!(s.time(10.0) > 2.0);
    // With an output, the picture ready isn't enough: the sound must play.
    s.output = true;
    s.restart(5.0);
    s.ready = true;
    std::thread::sleep(Duration::from_millis(5));
    assert_eq!(s.time(10.0), 5.0, "with an output, the time stands until the sound plays");
    assert!(!s.running(), "and isn't said to move");
}

/// At a speed, each second of sound played out is that many seconds of the
/// timeline (clock.rs `State::speed`: "How many seconds of the timeline a
/// second of play is"; `Player::set_speed`: "Plays `speed` times as fast").
#[test]
fn the_time_runs_at_the_speed() {
    let mut s = paused_at(2.0);
    s.playing = true;
    s.speed = 1.5;
    let played = Arc::new(sound::Played::default());
    s.sound = Some(Sound { played: played.clone(), rate: 100, live: true });
    played.set(200);
    assert_eq!(s.time(10.0), 5.0, "two seconds played out are three of the timeline");
}

/// A player closed while a frame is still being decoded, the one playing or
/// one previewed, lets go of everything at once: its threads end, and with
/// them the frames it held and its ffmpeg (clock.rs `Inner::is_now`: "no seek
/// since, nor the player closed").
#[test]
fn a_closed_player_waits_for_no_frame() {
    let dir = TempDir::new("closed");
    let fake = Ffmpeg::at(dir.join("bin/ffmpeg"));
    let mut media = Media::video(10.0);
    let video = media.video.as_mut().unwrap();
    (video.width, video.height) = (64, 36);
    let file = dir.join("a.mp4");
    media.write(&file);
    let player = Player::open_file(fake.path(), &file).unwrap();
    eventually("the first frame", || player.shown().is_some());

    let (sought, previewed) = (Gate::new(), Gate::new());
    fake.holds_decodes(&sought);
    player.seek(5.0);
    sought.reached();
    fake.holds_decodes(&previewed);
    let previewer = player.previewer();
    let preview = std::thread::spawn(move || previewer.preview(8.0).is_some());
    previewed.reached();
    let inner = Arc::downgrade(&player.inner);
    drop(player);
    // Neither is ever decoded: the gates stay shut.
    eventually("nothing left of it", || inner.strong_count() == 0);
    assert!(!preview.join().unwrap(), "and no frame previewed");
}

/// A player opened at a time shows the frame there first, and none before
/// it: a file, or a timeline (clock.rs `open_file_at`, `open_at`).
#[test]
fn a_player_opened_at_a_time_shows_nothing_before_it() {
    let dir = TempDir::new("opened-at");
    let fake = Ffmpeg::at(dir.join("bin/ffmpeg"));
    let mut media = Media::video(10.0);
    let video = media.video.as_mut().unwrap();
    (video.width, video.height) = (64, 36);
    let file = dir.join("a.mp4");
    media.write(&file);
    let players = [
        Player::open_file_at(fake.path(), &file, 5.0).unwrap(),
        Player::open_at(fake.path(), Timeline::file(&file, 10.0), 5.0).unwrap(),
    ];
    for player in players {
        assert_eq!(player.time(), 5.0);
        eventually("a frame", || player.shown().is_some());
        assert_eq!((player.shown(), player.counts().0), (Some(5.0), 1));
    }
}

/// A timeline made longer just as the old one's end is reached plays on from
/// there, not ended at the new end with what was added unplayed (clock.rs
/// `end`: "Made longer just then, it plays on from there").
#[test]
fn a_timeline_made_longer_as_it_ends_plays_on() {
    let gap = |at: f64| Stretch { at, length: 1.0, piece_id: None, source: None, from: 0.0, sound: None };
    let player = Player::open(Path::new("ffmpeg"), Timeline::from_stretches(vec![gap(0.0), gap(1.0)])).unwrap();
    let epoch = player.inner.state.lock().unwrap().epoch;
    // Its thread came to the end of the first alone.
    end(&player.inner, epoch, 1.0);
    let s = player.inner.state.lock().unwrap();
    assert_eq!((s.at, s.ended, s.epoch), (1.0, false, epoch + 1));
}

/// Near a file's end, the preview decoder has read all it will once the
/// file is read out, short of the half second it reads on elsewhere
/// (clock.rs `Decoder::fill`: "whether it's to read more when there's
/// more"): its thread then waits, rather than looking again and again.
#[test]
fn a_preview_decoder_is_done_at_the_files_end() {
    let dir = TempDir::new("preview-end");
    let ffmpeg = Ffmpeg::at(dir.join("bin/ffmpeg"));
    let mut source = Media::video(4.0);
    let video = source.video.as_mut().unwrap();
    (video.width, video.height) = (64, 36);
    let file = dir.join("a.mp4");
    source.write(&file);
    let picture = decode::probe(ffmpeg.path(), &file).unwrap().picture.unwrap();
    let stretch = Timeline::file(&file, 4.0).stretches()[0].clone();
    let mut decoder = Decoder::start(ffmpeg.path(), &stretch, picture, 3.9).unwrap();
    decoder.until = 4.4;
    eventually("it's done", || !decoder.fill());
    assert_eq!(decoder.frames.len(), 3, "the last three frames, all held");
}

/// A player on a fake file of four seconds, for its previews: frame N shows
/// at N / 30 s.
struct Previewed {
    player: Player,
    ffmpeg: Ffmpeg,
    /// How many times ffmpeg had run by the first preview.
    before: usize,
    _dir: TempDir,
}

impl Previewed {
    /// The file `size` large, played as `length` seconds, previewed at frame `n`.
    fn at(n: u32, size: (u32, u32), length: f64) -> Previewed {
        let dir = TempDir::new("previewed");
        let ffmpeg = Ffmpeg::at(dir.join("bin/ffmpeg"));
        let mut source = Media::video(4.0);
        let video = source.video.as_mut().unwrap();
        (video.width, video.height) = size;
        let file = dir.join("a.mp4");
        source.write(&file);
        let player = Player::open(ffmpeg.path(), Timeline::file(&file, length)).unwrap();
        eventually("the first frame shows", || player.shown().is_some());
        let mut previewed = Previewed { player, ffmpeg, before: 0, _dir: dir };
        previewed.shows(n);
        previewed.before = previewed.ffmpeg.runs().len();
        previewed
    }

    /// Previews frame `n`: it's that one, exactly.
    fn shows(&self, n: u32) {
        let preview = self.player.preview(n as f64 / 30.0).unwrap_or_else(|| panic!("no frame {n}"));
        let f = &preview.frame;
        assert_eq!(media::frame_number(&f.yuv, f.width, f.height, 0), Some(n as u64));
        assert!(preview.exact, "frame {n}");
    }

    /// The preview decoder has read as far as frame `n`.
    fn read_to(&self, n: u32) -> bool {
        let slot = self.player.inner.preview.lock().unwrap();
        slot.as_ref().and_then(|d| d.frames.back()).is_some_and(|f| f.pts > n as f64 / 30.0 - 1e-6)
    }

    /// How many decoders were started since the first preview's.
    fn started(&self) -> usize {
        self.ffmpeg.runs().len() - self.before
    }
}

const HD: (u32, u32) = (1920, 1080);
const UHD: (u32, u32) = (3840, 2160);

/// The preview decoder follows the pointer: with all the frames it may
/// hold, it lets the oldest go to read on past the one last looked at, and
/// keeps some before that one (clock.rs `Decoder::fill`: "the pointer
/// moving on finds its next frames read, and moving back a little, those
/// before"). In 4K, where eight frames are all it may hold.
#[test]
fn a_full_preview_decoder_reads_on_as_the_pointer_moves_on() {
    let previewed = Previewed::at(30, UHD, 4.0);
    eventually("it holds all it may", || previewed.read_to(37));
    previewed.shows(36);
    eventually("it reads on past the frame looked at", || previewed.read_to(39));
    previewed.shows(39);
    previewed.shows(37);
    assert_eq!(previewed.started(), 0, "all from the one decoder");
    let held = previewed.player.inner.preview.lock().unwrap().as_ref().map_or(0, |d| d.bytes);
    assert!(held <= HOLD_BYTES, "{held} bytes held");
}

/// A frame a little past those read is waited for on the decoder there
/// (clock.rs `PREVIEW_NEAR`: "past them, it's read on to"); one far past
/// them is started at.
#[test]
fn a_frame_just_past_those_read_comes_from_the_same_decoder() {
    let previewed = Previewed::at(30, UHD, 4.0);
    eventually("it holds all it may", || previewed.read_to(37));
    previewed.shows(45);
    assert_eq!(previewed.started(), 0, "read on to");
    previewed.shows(100);
    assert_eq!(previewed.started(), 1, "started there");
}

/// The pointer moving back a frame at a time starts a decoder only every so
/// many frames (clock.rs `Decoder::start_before`: "Those frames are held for
/// the next previews, each of which would else start a decoder of its own"):
/// every fifth in 4K, every sixteenth in 1080p.
#[test]
fn moving_back_a_frame_at_a_time_starts_few_decoders() {
    for (size, most) in [(UHD, 6), (HD, 2)] {
        let previewed = Previewed::at(60, size, 4.0);
        for n in (30..60).rev() {
            previewed.shows(n);
        }
        let started = previewed.started();
        assert!(started <= most, "{started} decoders for thirty frames back at {size:?}");
    }
}

/// Before a stretch's first frame there's nothing to hold: moving back to
/// the start ends on it (clock.rs `Decoder::start_before`: "not from before
/// the stretch").
#[test]
fn moving_back_reaches_the_files_first_frame() {
    let previewed = Previewed::at(3, HD, 4.0);
    for n in (0..3).rev() {
        previewed.shows(n);
    }
    assert_eq!(previewed.started(), 1);
}

/// Swinging back and forth over more than it keeps behind the pointer, the
/// preview decoder is started over at most once a swing.
#[test]
fn swinging_back_and_forth_starts_at_most_a_decoder_a_swing() {
    for (size, wide) in [(HD, 20), (HD, 30), (UHD, 8)] {
        let previewed = Previewed::at(60, size, 4.0);
        for _ in 0..5 {
            for n in (61..=60 + wide).chain((60..60 + wide).rev()) {
                previewed.shows(n);
            }
        }
        let started = previewed.started();
        assert!(started <= 5, "{started} decoders for five swings of {wide} frames at {size:?}");
    }
}

/// Where the picture ends before the timeline does (a longer sound), there's
/// no frame, and asking for one starts nothing: the decoder there has read
/// to the end, and still gives the last frame (clock.rs `Decoder::read_to`:
/// "None if the file ends before it").
#[test]
fn past_the_pictures_end_no_decoder_is_started() {
    let previewed = Previewed::at(118, HD, 5.0);
    assert!(previewed.player.preview(122.0 / 30.0).is_none());
    assert!(previewed.player.preview(124.0 / 30.0).is_none());
    previewed.shows(119);
    assert_eq!(previewed.started(), 0);
}
