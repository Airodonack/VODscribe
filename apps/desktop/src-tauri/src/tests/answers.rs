//! What the commands may answer has the keys and kinds the page declares for
//! it (src/lib/api.ts), a test a type. What the app answers in any test is
//! held against api.ts already (`TestApp::invoke`); these are for what tests
//! seldom reach: each type with everything that may be missing missing, and
//! in every state it has. The types of crates/core are here, the app's own
//! beside the commands that make them.

use std::collections::BTreeMap;

use vodscribe_core::annotations::{Account, Activity, CastMember, Offer, Pov, Video, VodAnnotations};
use vodscribe_core::chat::{ChatPart, Kind};
use vodscribe_core::db::{
    Availability, ChatLine, ChatStatus, ChatWindow, Clip, ClipBar, ClipStatus, Mark, MarkDetail, Status, Vod,
};
use vodscribe_core::edits::{Edit, EditRange};
use vodscribe_core::fetch::VodInfo;
use vodscribe_core::layers::{Channel, Layer, MarkSources, Term, Timeline};
use vodscribe_core::settings::{
    ClipCodec, ClipEncoding, ClipQuality, Device, EmoteProvider, EmoteProviders, Settings, Theme, UseVodscription,
};
use vodscribe_core::stretches::{Stretch, Transcribed};

use crate::testkit::api_ts::answers;

const EVERY_STATUS: [Status; 7] = [
    Status::Queued,
    Status::Downloading,
    Status::Ready,
    Status::Transcribing,
    Status::Paused,
    Status::Done,
    Status::Error,
];

/// A status added doesn't compile until it's here too: list it above, unless
/// it's only a VOD's, as `None` is.
const _: fn(Status) = |status| match status {
    Status::Queued
    | Status::Downloading
    | Status::Ready
    | Status::Transcribing
    | Status::Paused
    | Status::Done
    | Status::Error
    | Status::None => {}
};

const EVERY_CLIP_STATUS: [ClipStatus; 4] =
    [ClipStatus::Waiting, ClipStatus::Cutting, ClipStatus::Ready, ClipStatus::Error];

/// As for `Status`.
const _: fn(ClipStatus) = |status| match status {
    ClipStatus::Waiting | ClipStatus::Cutting | ClipStatus::Ready | ClipStatus::Error => {}
};

const EVERY_CHAT_KIND: [Kind; 4] = [Kind::Message, Kind::Sub, Kind::Gift, Kind::Tip];

/// As for `Status`.
const _: fn(Kind) = |kind| match kind {
    Kind::Message | Kind::Sub | Kind::Gift | Kind::Tip => {}
};

/// Every codec, and every quality among them.
const ENCODINGS: [ClipEncoding; 4] = [
    ClipEncoding { codec: ClipCodec::H264, quality: ClipQuality::Proxy },
    ClipEncoding { codec: ClipCodec::H265, quality: ClipQuality::Standard },
    ClipEncoding { codec: ClipCodec::Dnxhr, quality: ClipQuality::High },
    ClipEncoding { codec: ClipCodec::Prores, quality: ClipQuality::High },
];

/// A VOD with everything known of it.
fn full_vod() -> Vod {
    Vod {
        id: 1,
        info: VodInfo {
            platform: "twitch".into(),
            platform_id: "v1".into(),
            url: "https://www.twitch.tv/videos/1".into(),
            title: "Day 3".into(),
            channel: Some("Ada".into()),
            channel_login: Some("ada".into()),
            channel_url: Some("https://www.twitch.tv/ada".into()),
            duration: Some(3600.0),
            thumbnail: Some("https://example.com/1.jpg".into()),
            published: Some("2026-10-14".into()),
            started_at: Some("2026-10-14T18:00:05Z".into()),
        },
        status: Status::Error,
        progress: 0.5,
        error: Some("It broke.".into()),
        stretch: Some(2),
        transcribed: Transcribed::Some,
        waiting: 1,
        added_at: 1_760_000_000,
        note: Some("Transcribed on the CPU.".into()),
        thumb: Some("1.jpg".into()),
        source_path: Some("/videos/Day 3.mp4".into()),
        received: true,
        media: true,
        audio_only: true,
        outdated: true,
        chat: ChatStatus::Failed,
        chat_error: Some("It broke.".into()),
        listed: true,
        annotations: Availability::Available,
        annotations_newer: true,
        partial: true,
        muted: vec![(60.0, 90.0)],
    }
}

/// VODs as the commands answer them: with everything known of them, with
/// all that may be missing missing, and in every state.
fn vods() -> Vec<Vod> {
    let full = full_vod();
    let bare = Vod {
        info: VodInfo {
            channel: None,
            channel_login: None,
            channel_url: None,
            duration: None,
            thumbnail: None,
            published: None,
            started_at: None,
            ..full.info.clone()
        },
        status: Status::None,
        error: None,
        stretch: None,
        note: None,
        thumb: None,
        source_path: None,
        chat_error: None,
        ..full.clone()
    };
    let mut vods = vec![full, bare.clone()];
    vods.extend(EVERY_STATUS.map(|status| Vod { status, ..bare.clone() }));
    vods.extend(
        [Transcribed::None, Transcribed::Some, Transcribed::All].map(|transcribed| Vod { transcribed, ..bare.clone() }),
    );
    vods.extend(
        [ChatStatus::Pending, ChatStatus::Done, ChatStatus::None, ChatStatus::Failed]
            .map(|chat| Vod { chat, ..bare.clone() }),
    );
    vods.extend(
        [Availability::Unknown, Availability::None, Availability::Available]
            .map(|annotations| Vod { annotations, ..bare.clone() }),
    );
    vods
}

/// Clips as the commands answer them: a VOD's and an edit's, made and not,
/// in every state.
pub(crate) fn clips() -> Vec<Clip> {
    let full = Clip {
        id: 1,
        vod_id: 1,
        start: 10.0,
        end: 20.0,
        title: "Clip at 0:10".into(),
        status: ClipStatus::Ready,
        file_path: Some("/clips/1.mp4".into()),
        error: Some("It broke.".into()),
        shown: true,
        revision: 3,
        bar: Some(ClipBar::Vod { id: 1 }),
        length: 10.0,
        encoding: Some(ENCODINGS[0]),
        plain: true,
    };
    let bare = Clip { file_path: None, error: None, bar: None, encoding: None, ..full.clone() };
    let mut clips = vec![full.clone(), bare.clone(), Clip { bar: Some(ClipBar::Edit { id: 2 }), ..full }];
    clips.extend(EVERY_CLIP_STATUS.map(|status| Clip { status, ..bare.clone() }));
    clips.extend(ENCODINGS.map(|encoding| Clip { encoding: Some(encoding), ..bare.clone() }));
    clips
}

/// Edits as the commands answer them: listed, and a clip of a VOD's or an
/// edit's bar open in the editor; rendered and not; in every state.
pub(crate) fn edits() -> Vec<Edit> {
    let full = Edit {
        id: 2,
        title: "Best of".into(),
        status: ClipStatus::Ready,
        file_path: Some("/clips/2.mp4".into()),
        error: Some("It broke.".into()),
        revision: 3,
        current: true,
        encoding: Some(ENCODINGS[0]),
        pieces: 1,
        length: 10.0,
        vod_ids: vec![1],
        ranges: vec![EditRange { vod_id: 1, start: 10.0, end: 20.0 }],
        snippet_of: Some(ClipBar::Vod { id: 1 }),
    };
    let bare = Edit {
        file_path: None,
        error: None,
        encoding: None,
        pieces: 0,
        vod_ids: Vec::new(),
        ranges: Vec::new(),
        snippet_of: None,
        ..full.clone()
    };
    let mut edits = vec![full.clone(), bare.clone(), Edit { snippet_of: Some(ClipBar::Edit { id: 3 }), ..full }];
    edits.extend(EVERY_CLIP_STATUS.map(|status| Edit { status, ..bare.clone() }));
    edits
}

/// A chat's messages: one written, with an emote, and every event.
pub(crate) fn chat_lines() -> Vec<ChatLine> {
    let full = ChatLine {
        id: 1,
        time: 10.0,
        author: "ada".into(),
        color: Some("#ff0000".into()),
        parts: vec![
            ChatPart::Text { text: "hello ".into() },
            ChatPart::Emote { name: "Kappa".into(), url: "https://example.com/25.png".into() },
        ],
        kind: Kind::Tip,
        amount: Some(100.0),
        platform: Some("twitch".into()),
        vod_id: Some(1),
    };
    let bare = ChatLine { color: None, amount: None, platform: None, vod_id: None, ..full.clone() };
    let mut lines = vec![full];
    lines.extend(EVERY_CHAT_KIND.map(|kind| ChatLine { kind, ..bare.clone() }));
    lines
}

/// src/lib/api.ts `Vod`.
#[test]
fn a_vod_is_answered_as_the_page_declares_it() {
    answers("list_vods", &vods());
}

/// src/lib/api.ts `Clip`.
#[test]
fn a_clip_is_answered_as_the_page_declares_it() {
    answers("list_clips", &clips());
}

/// src/lib/api.ts `Edit`.
#[test]
fn an_edit_is_answered_as_the_page_declares_it() {
    answers("list_edits", &edits());
}

/// src/lib/api.ts `Mark`: a cut, a chapter and a highlight, the user's and
/// an import's.
#[test]
fn a_mark_is_answered_as_the_page_declares_it() {
    let cut = Mark { id: 1, vod_id: 1, kind: "cut".into(), start: 10.0, text: None, detail: MarkDetail::default() };
    let chapter = Mark {
        kind: "chapter".into(),
        text: Some("The heist".into()),
        detail: MarkDetail { icon: Some("🎮".into()), source: "annotations".into(), ..MarkDetail::default() },
        ..cut.clone()
    };
    let highlight = Mark {
        kind: "highlight".into(),
        text: Some("The getaway".into()),
        detail: MarkDetail {
            end: Some(20.0),
            category: Some("hype".into()),
            note: Some("They got away.".into()),
            cast: vec!["Ada".into()],
            icon: None,
            source: "annotations".into(),
            imported_as: Some("highlight 1".into()),
        },
        ..cut.clone()
    };
    answers("list_marks", &[cut, chapter, highlight]);
}

/// src/lib/api.ts `Stretch`: transcribed, or a request in each of its states.
#[test]
fn a_stretch_is_answered_as_the_page_declares_it() {
    let full = Stretch {
        id: 1,
        vod_id: 1,
        start: 10.0,
        end: Some(20.0),
        status: Status::Done,
        progress: 1.0,
        reached: Some(20.0),
        error: Some("It broke.".into()),
        model: Some("parakeet".into()),
        asked_by: Some(2),
        audio: Some("/audio/1.opus".into()),
        audio_here: true,
    };
    let bare =
        Stretch { end: None, reached: None, error: None, model: None, asked_by: None, audio: None, ..full.clone() };
    let mut stretches = vec![full];
    stretches.extend(EVERY_STATUS.map(|status| Stretch { status, ..bare.clone() }));
    answers("transcript_stretches", &stretches);
}

/// src/lib/api.ts `VodAnnotations`, with its `CastMember`, `Activity` and
/// `Pov`.
#[test]
fn a_vods_annotations_are_answered_as_the_page_declares_them() {
    let accounts = ["twitch", "kick", "youtube"].map(|site| Account { platform: site.into(), login: "ada".into() });
    let member = |account: Option<Account>| CastMember {
        name: "Ada".into(),
        aliases: vec!["The Countess".into()],
        role: "host".into(),
        player: Some("ada".into()),
        account,
        streamer: Some("ada".into()),
    };
    let mut cast = vec![CastMember { aliases: Vec::new(), player: None, streamer: None, ..member(None) }];
    cast.extend(accounts.clone().map(|account| member(Some(account))));
    let full = VodAnnotations {
        cast,
        activity: [Some("Chess".to_string()), None]
            .map(|name| Activity { start: 0.0, end: 60.0, kind: "game".into(), name })
            .to_vec(),
        povs: accounts
            .map(|account| Pov {
                player: "Ada".into(),
                video: Video { platform: account.platform.clone(), id: "v2".into() },
                account,
                start: "2026-10-14T18:00:05Z".into(),
                duration: 3600.0,
            })
            .to_vec(),
        contexts: vec!["nopixel".into()],
    };
    let bare = VodAnnotations { cast: Vec::new(), activity: Vec::new(), povs: Vec::new(), contexts: Vec::new() };
    answers("vod_annotations", &Some(full));
    answers("vod_annotations", &Some(bare));
}

/// src/lib/api.ts `AnnotationsOffer`.
#[test]
fn an_offer_of_annotations_is_answered_as_the_page_declares_it() {
    for available in [Availability::Unknown, Availability::None, Availability::Available] {
        answers("annotations_offer", &Offer { available, up_to_date: true, local_transcript: false, newer: false });
    }
}

/// The settings as `get_settings` answers them, which `Settings::load` has
/// made whole (`normalized`): as they start, and with each choice made.
fn settings() -> Vec<Settings> {
    let first = Settings::default();
    let chosen = Settings {
        device: Device::Gpu,
        theme: Theme::Light,
        emote_providers: EmoteProviders::from(vec![EmoteProvider { id: "7tv".into(), on: true }]),
        video_height: Some(720),
        key_bindings: BTreeMap::from([("play".to_string(), vec!["k".to_string()]), ("stop".to_string(), Vec::new())]),
        show_keys: true,
        ..Settings::default()
    };
    let mut all = vec![first, chosen, Settings { theme: Theme::Dark, ..Settings::default() }];
    all.extend(ENCODINGS.map(|made| Settings {
        clip_codec: Some(made.codec),
        clip_quality: Some(made.quality),
        ..Settings::default()
    }));
    all.extend(
        [UseVodscription::Ask, UseVodscription::Always, UseVodscription::Never]
            .map(|chosen| Settings { use_vodscription: Some(chosen), ..Settings::default() }),
    );
    all.into_iter().map(Settings::normalized).collect()
}

/// src/lib/api.ts `Settings`.
#[test]
fn the_settings_are_answered_as_the_page_declares_them() {
    settings().iter().for_each(|settings| answers("get_settings", settings));
}

/// src/lib/api.ts `TimelineSettings`, with its `Layer`; the events drawn
/// are never plain messages (crates/core `layers::Timeline`).
#[test]
fn the_timelines_layers_are_answered_as_the_page_declares_them() {
    let term = |emote: Option<String>| Term { text: "Kappa".into(), emote };
    let layer = Layer {
        id: "laughs".into(),
        name: "Laughs".into(),
        color: "#ff0000".into(),
        terms: vec![term(None), term(Some("https://example.com/25.png".into()))],
        visible: true,
        channel: Some(Channel { platform: "twitch".into(), channel: "ada".into() }),
    };
    let timeline = Timeline {
        layers: vec![layer.clone(), Layer { channel: None, ..layer }],
        events: vec![Kind::Sub, Kind::Gift, Kind::Tip],
        marks: MarkSources { user: true, imported: false },
    };
    answers("get_timeline", &timeline);
}

/// src/lib/api.ts `ChatWindow`, with its `ChatLine` and `ChatPart`.
#[test]
fn a_window_of_chat_is_answered_as_the_page_declares_it() {
    answers("chat_windows", &[ChatWindow { messages: chat_lines(), total: 9 }]);
}
