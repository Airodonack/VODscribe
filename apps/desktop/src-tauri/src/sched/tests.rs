//! The specs of the scheduler (`Sched`): which step begins, and when. They
//! run on a `Shop`: a clock that moves only when told, to the next step's
//! end, and steps that do nothing but take their time. No threads and no
//! waiting, so each test is one order of events, the same every run.

use super::*;

use std::collections::VecDeque;

use Resource::{Bulk, Cpu, Disk, Encode, Gpu, Light, Net, Ready};

/// Queues whose jobs' steps are known ahead, each with how long it takes.
/// Each looks for a step only when woken, as a queue's thread does: by a
/// change (`look`), or by another queue's look that says so (`Looked::changed`).
struct Shop {
    sched: Sched,
    lanes: Vec<Lane>,
    clock: u64,
    /// The steps running, each with when it ends.
    ends: Vec<(u64, RunId)>,
    /// Each job's steps after the one it's at, and how long that one takes.
    after: BTreeMap<JobId, VecDeque<(Step, u64)>>,
    takes: BTreeMap<JobId, u64>,
    /// Each step begun: when, and the job it began for.
    begun: Vec<(u64, JobId)>,
    /// The jobs over, in the order they ended.
    over: Vec<JobId>,
    /// The jobs their queue refuses for now.
    refuses: BTreeSet<JobId>,
}

impl Shop {
    /// One with `lanes` queues, with no number of places.
    fn new(limits: Limits, lanes: usize) -> Self {
        Self::with_places(limits, lanes, None)
    }

    fn with_places(limits: Limits, lanes: usize, places: Option<usize>) -> Self {
        let mut sched = Sched::new(limits);
        let lanes: Vec<Lane> = (0..lanes).map(|_| sched.lane(places)).collect();
        for &lane in &lanes {
            sched.open(lane, true);
        }
        Shop {
            sched,
            lanes,
            clock: 0,
            ends: Vec::new(),
            after: BTreeMap::new(),
            takes: BTreeMap::new(),
            begun: Vec::new(),
            over: Vec::new(),
            refuses: BTreeSet::new(),
        }
    }

    /// Asks queue `lane` for a job of `steps`, and has what may begin begin.
    fn ask(&mut self, lane: usize, class: Class, steps: impl IntoIterator<Item = (Step, u64)>) -> JobId {
        let mut steps: VecDeque<_> = steps.into_iter().collect();
        let (first, takes) = steps.pop_front().expect("a step");
        let id = self.sched.add(self.lanes[lane], class, first);
        self.after.insert(id, steps);
        self.takes.insert(id, takes);
        self.look();
        id
    }

    /// Asks queue `lane` for a job of one step that needs `needs` for `takes`.
    fn one(&mut self, lane: usize, needs: &[Resource], takes: u64) -> JobId {
        self.ask(lane, Class::Asked, [(Step::needing(needs), takes)])
    }

    /// Something changed: wakes every queue.
    fn look(&mut self) {
        self.look_from(0);
    }

    /// `look`, queue `first` looking first. Each begins all it can, looking
    /// again too once a job has joined a step, as its thread does; and once
    /// all are asleep again none could begin more. Nor is more of anything
    /// in use than there is.
    fn look_from(&mut self, first: usize) {
        let mut woken: VecDeque<Lane> = self.lanes.clone().into();
        woken.rotate_left(first);
        let mut looks = 0;
        while let Some(lane) = woken.pop_front() {
            looks += 1;
            assert!(looks < 2000, "the queues wake each other without end");
            loop {
                let looked = self.start(lane);
                if looked.changed {
                    for &other in &self.lanes {
                        if other != lane && !woken.contains(&other) {
                            woken.push_back(other);
                        }
                    }
                }
                if let Some(Begun { run, id, .. }) = looked.begun {
                    self.ends.push((self.clock + self.takes[&id], run));
                    self.begun.push((self.clock, id));
                } else if looked.joined.is_empty() {
                    break;
                }
            }
        }
        for lane in self.lanes.clone() {
            let looked = self.start(lane);
            assert!(looked.begun.is_none() && !looked.changed, "a queue sleeps that could begin a job");
        }
        for (resource, taken) in self.sched.taken() {
            let most = self.sched.limit(resource) + extra(resource, Class::Urgent);
            assert!(taken <= most, "{taken} of {resource:?} in use, of {most}");
        }
    }

    fn start(&mut self, lane: Lane) -> Looked {
        let refuses = &self.refuses;
        self.sched.start(lane, |id| !refuses.contains(&id))
    }

    /// Moves the clock to the next step's end, and on from there; false if
    /// none was running.
    fn step(&mut self) -> bool {
        let Some(at) = (0..self.ends.len()).min_by_key(|&at| self.ends[at]) else { return false };
        let (now, run) = self.ends.remove(at);
        self.clock = now;
        self.sched.ended(run);
        let over: Vec<JobId> = self.lanes.iter().flat_map(|&lane| self.sched.over(lane)).collect();
        for id in over {
            match self.after.get_mut(&id).and_then(VecDeque::pop_front) {
                Some((step, takes)) => {
                    self.takes.insert(id, takes);
                    self.sched.go_on(id, step);
                }
                None => {
                    self.sched.done(id);
                    self.over.push(id);
                }
            }
        }
        self.look();
        true
    }

    /// Runs till nothing does.
    fn finish(&mut self) {
        while self.step() {}
    }

    /// Stops job `id`: over now, or once its step has ended.
    fn stop(&mut self, id: JobId) {
        if self.sched.stop(id) == Stopped::Ending {
            self.after.insert(id, VecDeque::new());
        } else {
            self.sched.done(id);
            self.over.push(id);
        }
    }

    /// Whether job `id` has a step running.
    fn runs(&self, id: JobId) -> bool {
        matches!(self.sched.jobs.get(&id).map(|j| j.state), Some(State::Running(_)))
    }

    /// When job `id` first began.
    fn began(&self, id: JobId) -> Option<u64> {
        self.begun.iter().find(|&&(_, job)| job == id).map(|&(at, _)| at)
    }

    /// The jobs begun, in order.
    fn order(&self) -> Vec<JobId> {
        self.begun.iter().map(|&(_, id)| id).collect()
    }
}

/// A computer with room for one job on the processor, and a graphics card.
fn small() -> Limits {
    Limits::of(4, true)
}

/// A section of VOD `vod`: `asked`, and what's playable of the section.
fn footage(vod: i64, asked: (f64, f64), plays: (f64, f64)) -> Makes {
    Makes::Footage { vod, asked, plays }
}

/// What the computer has sets how much works at once: below 8 cores, one
/// job that takes the whole processor, else two; on the graphics card one,
/// if there's a card for it.
#[test]
fn the_computer_says_how_much_works_at_once() {
    let on = |cores, gpu| {
        let limits = Limits::of(cores, gpu);
        (limits.cpu, limits.gpu)
    };
    assert_eq!([on(4, false), on(7, true), on(8, false), on(32, true)], [(1, 0), (1, 1), (2, 0), (2, 1)]);
}

/// Steps that need the same go in the order they were asked, whichever
/// queue they're in (module doc: "By class, then by when it was asked").
#[test]
fn what_needs_the_same_goes_in_the_order_asked_across_queues() {
    let mut shop = Shop::new(small(), 2);
    let asked: Vec<JobId> = [0, 1, 1, 0].map(|lane| shop.one(lane, &[Encode], 10)).into();
    assert_eq!(shop.order(), asked[..1], "one at a time");
    shop.finish();
    assert_eq!(shop.order(), asked);
    assert_eq!(shop.clock, 40);
}

/// A step begins past one asked before it that waits for something else
/// (module doc: "A step takes all it needs at once, or waits holding nothing").
#[test]
fn a_step_passes_one_that_waits_for_something_else() {
    let mut shop = Shop::new(small(), 1);
    let downloads = [0, 0, 0].map(|lane| shop.one(lane, &[Net], 100));
    let encode = shop.one(0, &[Encode, Cpu], 1);
    assert!(shop.runs(encode), "it waits behind a download");
    assert_eq!(downloads.map(|id| shop.runs(id)), [true, true, false], "two downloads at once");
}

/// A clip whose footage is here is made while another's downloads, and that
/// one is made once it's in: between its steps a job holds nothing.
#[test]
fn a_clip_is_made_while_anothers_footage_downloads() {
    let mut shop = Shop::new(small(), 1);
    let encode = || (Step::needing(&[Encode, Cpu]), 5);
    let far = shop.ask(0, Class::Asked, [(Step::needing(&[Net]), 100), encode()]);
    let here = shop.ask(0, Class::Asked, [encode()]);
    assert!(shop.runs(here));
    shop.finish();
    assert_eq!(shop.over, [here, far]);
    assert_eq!(shop.clock, 105);
}

/// A whole video waiting for the one before it keeps no section waiting; and
/// at its turn it goes ahead of the sections asked after it (module doc: "a
/// whole video waiting for its turn at `Bulk` keeps nothing from the
/// sections behind it").
#[test]
fn a_whole_video_waiting_holds_no_section_back_and_then_goes_next() {
    let mut shop = Shop::new(small(), 1);
    let first = shop.one(0, &[Net, Bulk], 95);
    let second = shop.one(0, &[Net, Bulk], 95);
    let sections: Vec<JobId> = (0..12).map(|_| shop.one(0, &[Net], 10)).collect();
    assert!(shop.runs(first) && shop.runs(sections[0]));
    shop.finish();
    let began: Vec<_> = sections.iter().map(|&id| shop.began(id).unwrap()).collect();
    assert_eq!(began[..10], [0, 10, 20, 30, 40, 50, 60, 70, 80, 90], "a section waited for the second video");
    assert_eq!(shop.began(second), Some(95), "it waited for later sections");
    assert_eq!(began[10..], [100, 110]);
}

/// A whole transcription waiting to download keeps nothing from a short one
/// asked after it, nor from a file's on this computer, though one place for
/// audio is taken already (`Resource`: "With `Ready` before `Bulk`, a whole
/// transcription waiting for the download of another would keep the last
/// place from every short one behind it").
#[test]
fn a_whole_transcription_waiting_holds_no_short_one_back() {
    let mut shop = Shop::new(small(), 1);
    let transcription =
        |needs: &[Resource], takes| [(Step::needing(needs).holding_ready(), takes), (Step::needing(&[Cpu]), 5)];
    for _ in 0..2 {
        shop.ask(0, Class::Asked, transcription(&[Net, Bulk], 3600));
    }
    let stretch = shop.ask(0, Class::Asked, transcription(&[Net], 20));
    let file = shop.ask(0, Class::Asked, transcription(&[], 2));
    shop.finish();
    assert_eq!([stretch, file].map(|id| shop.began(id)), [Some(0), Some(25)]);
}

/// A clip whose footage is here begins at once though many asked before it
/// wait to download theirs: waiting, they keep nothing of what it needs.
#[test]
fn a_clip_whose_footage_is_here_waits_for_no_download() {
    let mut shop = Shop::new(small(), 1);
    for _ in 0..6 {
        shop.ask(0, Class::Asked, [(Step::needing(&[Net]), 100), (Step::needing(&[Encode, Cpu]), 5)]);
    }
    let here = shop.one(0, &[Encode, Cpu], 5);
    assert_eq!(shop.began(here), Some(0));
}

/// The encodes ahead of a render on the graphics card keep the card from
/// nobody: it's kept for the render once it's next to encode (module doc:
/// "if it's the first waiting for the one it lacks").
#[test]
fn a_step_keeps_nothing_till_it_is_next_for_what_it_lacks() {
    let mut shop = Shop::new(small(), 1);
    for _ in 0..10 {
        shop.one(0, &[Encode, Cpu], 60);
    }
    let render = shop.one(0, &[Gpu, Encode], 100);
    let speech = shop.one(0, &[Gpu], 30);
    shop.finish();
    assert_eq!([speech, render].map(|id| shop.began(id)), [Some(0), Some(600)]);
}

/// A step that needs two things begins though later ones keep each of them
/// busy in turn, never both free at once (module doc: "a render that needs
/// both the graphics card and the encoder would never begin between speech
/// on the one and clips on the other, taking turns").
#[test]
fn a_step_that_needs_two_things_is_not_passed_forever() {
    let mut shop = Shop::new(small(), 1);
    // Speech ends at 4, 8, 12…, clips at 2, 6, 10…: never together.
    shop.one(0, &[Gpu], 4);
    shop.one(0, &[Encode], 2);
    let render = shop.one(0, &[Gpu, Encode], 10);
    for _ in 0..20 {
        shop.one(0, &[Gpu], 4);
        shop.one(0, &[Encode], 4);
    }
    shop.finish();
    let began = shop.began(render).expect("never rendered");
    // The clip begun at 2 ends at 6; the card, free at 4, was kept for it.
    assert_eq!(began, 6, "passed by what was asked after it");
}

/// Work without end asked for after a step never keeps it from beginning
/// (module doc: "The step asked first in its class is first in line for
/// whatever it lacks").
#[test]
fn a_stream_of_later_work_never_starves_a_step() {
    for needs in [&[Net, Bulk][..], &[Gpu, Encode], &[Encode, Cpu], &[Net, Disk, Cpu], &[Light, Gpu, Encode, Cpu]] {
        let mut shop = Shop::new(small(), 1);
        for (at, &need) in needs.iter().enumerate() {
            for _ in 0..shop.sched.limit(need) {
                shop.one(0, &[need], 5 + 3 * at as u64);
            }
        }
        let id = shop.one(0, needs, 1);
        for _ in 0..100 {
            // Always one more waiting for each thing it needs.
            for (at, &need) in needs.iter().enumerate() {
                shop.one(0, &[need], 7 + at as u64);
            }
            shop.step();
        }
        let began = shop.began(id).unwrap_or_else(|| panic!("the step that needs {needs:?} never began"));
        assert!(began <= 14 * needs.len() as u64, "{needs:?} began only at {began}");
    }
}

/// A numbers' source for made-up work: the same numbers for the same seed.
struct Dice(u64);

impl Dice {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % n
    }

    fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }

    /// Any of the jobs, if there is one.
    fn any(&mut self, sched: &Sched) -> Option<JobId> {
        let jobs: Vec<JobId> = sched.jobs.keys().copied().collect();
        (!jobs.is_empty()).then(|| jobs[self.below(jobs.len() as u64) as usize])
    }
}

/// A mix of 60 jobs of every kind on four queues, asked for as others run,
/// with sections and videos shared, jobs stopped or refused for a while, and
/// the graphics card and the pictures claimed now and then; to its end.
fn mix(seed: u64, places: Option<usize>) {
    let mut dice = Dice(seed);
    let mut shop = Shop::with_places(Limits::of(if seed.is_multiple_of(2) { 4 } else { 16 }, true), 4, places);
    let mut asked = 0;
    while asked < 60 || !shop.ends.is_empty() {
        if asked < 60 {
            asked += 1;
            let class = [Class::Urgent, Class::Asked, Class::Asked, Class::Background][dice.below(4) as usize];
            let steps: Vec<_> = made_up(&mut dice).into_iter().map(|step| (step, 1 + dice.below(20))).collect();
            shop.ask(dice.below(4) as usize, class, steps);
        }
        if let Some(id) = dice.one_in(5).then(|| dice.any(&shop.sched)).flatten() {
            shop.stop(id);
        }
        if let Some(id) = dice.one_in(5).then(|| dice.any(&shop.sched)).flatten() {
            shop.refuses.insert(id);
        }
        if dice.one_in(5) {
            shop.refuses.clear();
        }
        let resource = [Gpu, Light][dice.below(2) as usize];
        if dice.one_in(10) {
            shop.sched.claim(resource);
        } else if dice.one_in(2) {
            shop.sched.unclaim(resource);
        }
        shop.look_from(dice.below(4) as usize);
        if !dice.one_in(3) {
            shop.step();
        }
        if asked == 60 && shop.ends.is_empty() {
            shop.sched.claims.clear();
            shop.refuses.clear();
            shop.look();
        }
    }
    let left: Vec<_> = shop.sched.jobs.iter().map(|(id, job)| (id, &job.step.needs)).collect();
    assert!(left.is_empty(), "seed {seed}, places {places:?}: nothing runs, and these wait: {left:?}");
    assert_eq!(shop.over.len(), 60, "seed {seed}, places {places:?}");
    assert!(shop.sched.runs.is_empty() && shop.sched.taken().is_empty(), "seed {seed}: something is held yet");
}

/// The steps of a job of some kind.
fn made_up(dice: &mut Dice) -> Vec<Step> {
    let needing = Step::needing;
    let video = Makes::Video(dice.below(2) as i64);
    let mut section = || {
        let (a, b) = (dice.below(200) as f64, dice.below(200) as f64);
        let asked = (a.min(b), a.max(b));
        footage(dice.below(2) as i64, asked, ((asked.0 - 20.0).max(0.0), asked.1 + 30.0))
    };
    let (one, other) = (section(), section());
    match dice.below(9) {
        0 => vec![needing(&[Net]).making(one), needing(&[Encode, Cpu]), needing(&[Light])],
        1 => vec![needing(&[Net]).holding_ready().making(one), needing(&[Cpu])],
        // Failed on the card, then done on the processor.
        2 => vec![needing(&[Net, Bulk]).holding_ready().making(video), needing(&[Gpu]), needing(&[Cpu])],
        3 => vec![needing(&[]).holding_ready(), needing(&[Gpu])],
        4 => vec![needing(&[Net]).making(one), needing(&[Net]).making(other), needing(&[Gpu, Encode, Cpu])],
        5 => vec![needing(&[Net, Bulk]).making(video), needing(&[Disk])],
        6 => vec![needing(&[Disk]), needing(&[Net, Bulk]), needing(&[Disk])],
        7 => vec![needing(&[Disk])],
        _ => vec![needing(&[Light])],
    }
}

/// However work of every kind is mixed, no two jobs wait for each other: all
/// of it gets done, with no more of anything in use than there is, and no
/// queue sleeps while it could begin a job (`Shop::look_from`; module doc:
/// "Nothing waits in a circle"). With no number of places, as queues on
/// shared resources have it, and with one or two.
#[test]
fn no_mix_of_work_ever_waits_in_a_circle() {
    for places in [None, Some(1), Some(2)] {
        for seed in 0..100 {
            mix(seed, places);
        }
    }
}

/// Audio downloaded holds its place among those ready till its speech is
/// over, so no more than two pile up; another download waits for a place,
/// and not for the network (`Resource::Ready`: "A place for audio downloaded
/// and not yet transcribed").
#[test]
fn downloaded_audio_holds_its_place_till_it_is_transcribed() {
    let mut shop = Shop::new(small(), 2);
    let transcription = || [(Step::needing(&[Net]).holding_ready(), 1), (Step::needing(&[Cpu]), 50)];
    let ids = [0; 4].map(|lane| shop.ask(lane, Class::Asked, transcription()));
    while shop.clock < 1 {
        shop.step();
    }
    shop.step();
    assert_eq!(ids.map(|id| shop.runs(id)), [true, false, false, false], "one speaks, one is ready, two wait");
    let section = shop.one(1, &[Net], 1);
    assert!(shop.runs(section), "the network was kept for audio with nowhere to go");
    shop.finish();
    assert_eq!(ids.map(|id| shop.began(id).unwrap()), [0, 0, 51, 101], "each begins as a place is given back");
}

/// Two jobs that need the same made have it made once, begun by the one
/// that's first, and both go on once it's in (`Makes`: "one step makes it
/// for both").
#[test]
fn a_shared_step_runs_once_for_the_jobs_that_need_it() {
    let mut shop = Shop::new(small(), 2);
    let busy = [0, 0].map(|lane| shop.one(lane, &[Net], 10));
    let video =
        |then: Resource| [(Step::needing(&[Net, Bulk]).making(Makes::Video(7)), 100), (Step::needing(&[then]), 1)];
    let transcribed = shop.ask(1, Class::Asked, video(Cpu));
    let kept = shop.ask(0, Class::Asked, video(Disk));
    shop.finish();
    assert_eq!(
        shop.order(),
        [busy[0], busy[1], transcribed, kept, transcribed],
        "the download ran twice, or out of turn"
    );
    assert_eq!(shop.clock, 111);
}

/// A clip inside the section downloading for an edit waits for that one,
/// though its own section would be another; one that reaches past it, or of
/// another VOD, is its own (`Makes::has`).
#[test]
fn a_clip_inside_the_section_downloading_waits_for_that_one() {
    let edit = footage(1, (10.0, 60.0), (0.0, 90.0));
    let clip = |vod, from: f64, to| footage(vod, (from, to), ((from - 20.0).max(0.0), to + 30.0));
    let mut shop = Shop::new(small(), 1);
    let download = |makes| [(Step::needing(&[Net]).making(makes), 10)];
    shop.ask(0, Class::Asked, download(edit));
    let inside = shop.ask(0, Class::Asked, download(clip(1, 12.0, 18.0)));
    assert!(shop.runs(inside) && shop.begun.len() == 1, "downloaded again for the clip");
    let past = shop.ask(0, Class::Asked, download(clip(1, 80.0, 95.0)));
    assert_eq!(shop.order().last(), Some(&past), "it isn't all in that section");
    assert!(!edit.has(&clip(2, 12.0, 18.0)) && !edit.has(&Makes::Video(1)));
}

/// Stopping one of two jobs a step runs for lets it go on for the other;
/// stopping the last stops it (`Sched::stop`).
#[test]
fn a_shared_step_is_stopped_only_when_nobody_else_waits_for_it() {
    let mut shop = Shop::new(small(), 1);
    let video = || [(Step::needing(&[Net, Bulk]).making(Makes::Video(7)), 100)];
    let [first, second] = [0, 0].map(|lane| shop.ask(lane, Class::Asked, video()));
    assert_eq!(shop.sched.stop(first), Stopped::Shared);
    assert_eq!((shop.sched.over(shop.lanes[0]), shop.sched.goes_on(first)), (vec![first], false));
    shop.sched.done(first);
    assert!(shop.sched.goes_on(second), "stopped with the job it began for");
    assert_eq!(shop.sched.taken().get(&Bulk), Some(&1), "it let go of what the step still uses");
    assert_eq!(shop.sched.stop(second), Stopped::Ending);
    assert!(!shop.sched.goes_on(second));
    shop.finish();
    assert_eq!(shop.over, [second]);
    assert_eq!(shop.sched.stop(second), Stopped::Idle, "over already");
}

/// The jobs already waiting for what a step makes are with it from the
/// moment it begins, whichever queue they're in, and their queues are told:
/// nothing may look again till it's over (`Sched::start`: "Every job that
/// waits for what a step running makes joins it").
#[test]
fn jobs_already_waiting_join_a_shared_step_as_it_begins() {
    let mut sched = Sched::new(small());
    let lanes = [0; 2].map(|_| sched.lane(None));
    let [first, same, other] = [0, 0, 1].map(|at| {
        sched.open(lanes[at], true);
        sched.add(lanes[at], Class::Asked, Step::needing(&[Net, Bulk]).making(Makes::Video(7)))
    });
    let looked = sched.start(lanes[0], |_| true);
    let begun = looked.begun.expect("the first begins");
    assert_eq!((begun.id, looked.joined), (first, BTreeSet::from(lanes)));
    assert!(looked.changed, "what was kept for them is free");
    assert_eq!(sched.stop(first), Stopped::Shared, "it's stopped for those who wait for it too");
    assert!(!begun.stop.load(Ordering::Relaxed));
    sched.ended(begun.run);
    assert_eq!([sched.over(lanes[0]), sched.over(lanes[1])], [vec![first, same], vec![other]]);
}

/// So are those passed over before it: one its queue refuses a step of its
/// own, and one that waits for more than the step that begins needs.
#[test]
fn a_job_passed_over_joins_the_step_begun_after_it() {
    let mut sched = Sched::new(small());
    let [lane, busy] = [0; 2].map(|_| sched.lane(None));
    sched.open(lane, true);
    sched.open(busy, true);
    sched.add(busy, Class::Asked, Step::needing(&[Disk]));
    assert!(sched.start(busy, |_| true).begun.is_some());
    let video = |needs: &[Resource]| Step::needing(needs).making(Makes::Video(7));
    let [refused, waits, begins] =
        [&[Net][..], &[Disk, Net], &[Net]].map(|needs| sched.add(lane, Class::Asked, video(needs)));
    let looked = sched.start(lane, |id| id != refused);
    assert_eq!(looked.begun.map(|b| b.id), Some(begins));
    assert_eq!(sched.running(lane), [refused, waits, begins]);
}

/// Asked for again while its step is being stopped, what it makes is begun
/// anew once that has ended, never beside it: both would write one file.
#[test]
fn a_step_asked_for_as_it_is_stopped_runs_again_after() {
    let mut shop = Shop::new(small(), 1);
    let video = || [(Step::needing(&[Net]).making(Makes::Video(7)), 10)];
    let stopped = shop.ask(0, Class::Asked, video());
    shop.sched.stop(stopped);
    let again = shop.ask(0, Class::Asked, video());
    assert!(!shop.runs(again), "it joined a download that won't be done, or ran beside it");
    shop.finish();
    assert_eq!(shop.began(again), Some(10));
}

/// A job taken out while its step runs leaves what that uses in use till the
/// step has ended (`Sched::done`).
#[test]
fn a_step_stopping_holds_its_own_till_it_ends() {
    let mut shop = Shop::new(small(), 1);
    let gone = shop.one(0, &[Encode], 10);
    let next = shop.one(0, &[Encode], 1);
    shop.sched.done(gone);
    shop.look();
    assert!(!shop.runs(next), "two encodes at once");
    shop.finish();
    assert_eq!((shop.began(next), &shop.over[..]), (Some(10), &[next][..]));
}

/// The jobs waiting take the order they're put in, in the places those have
/// between them; put first, one goes before its own queue's others only
/// (`Sched::reorder`, `Sched::put_first`).
#[test]
fn jobs_moved_trade_places_and_one_put_first_goes_next() {
    let mut shop = Shop::new(small(), 2);
    let running = shop.one(0, &[Encode], 10);
    let [a, b, c] = [0; 3].map(|lane| shop.one(lane, &[Encode], 10));
    let other = shop.one(1, &[Encode], 10);
    let d = shop.one(0, &[Encode], 10);
    shop.sched.reorder(&[d, c, a]);
    assert_eq!(shop.sched.waiting(shop.lanes[0]), [d, b, c, a]);
    shop.sched.put_first(a);
    assert_eq!(shop.sched.waiting(shop.lanes[0]), [a, d, b, c]);
    assert_eq!(shop.sched.running(shop.lanes[0]), [running]);
    shop.finish();
    assert_eq!(shop.order(), [running, a, d, b, c, other], "d's place was before the other queue's");
}

/// The classes go before the order asked: what someone waits on now, then
/// what was asked for, then the background's (`Class`).
#[test]
fn what_is_waited_on_now_goes_first_and_the_background_last() {
    let mut shop = Shop::new(small(), 1);
    for _ in 0..2 {
        shop.one(0, &[Net], 10);
    }
    let ask = |class| (class, [(Step::needing(&[Net]), 10)]);
    let later = [ask(Class::Background), ask(Class::Asked), ask(Class::Urgent)];
    let [background, asked, urgent] = later.map(|(class, steps)| shop.ask(0, class, steps));
    shop.finish();
    assert_eq!(shop.order()[2..], [urgent, asked, background]);
}

/// A clip being dragged out is encoded beside the encode running, on a small
/// computer too; one such at a time, and nothing else is let in with it
/// (`extra`).
#[test]
fn a_dragged_clip_is_encoded_beside_a_long_render() {
    let mut shop = Shop::new(small(), 1);
    let render = shop.one(0, &[Encode, Cpu], 1000);
    let waiting = shop.one(0, &[Encode, Cpu], 10);
    let drag = || [(Step::needing(&[Encode, Cpu]), 5)];
    let [first, second] = [0, 0].map(|lane| shop.ask(lane, Class::Urgent, drag()));
    assert_eq!([render, waiting, first, second].map(|id| shop.runs(id)), [true, false, true, false]);
    shop.finish();
    assert_eq!([waiting, first, second].map(|id| shop.began(id)), [Some(1000), Some(0), Some(5)]);
}

/// While something's claimed, no step that needs it begins, nor keeps
/// anything else from the others; what runs on it goes on, and can tell
/// (`Sched::claim`).
#[test]
fn nothing_begins_on_what_is_claimed() {
    let mut shop = Shop::new(small(), 1);
    let running = shop.one(0, &[Light], 10);
    for resource in [Light, Gpu, Gpu] {
        shop.sched.claim(resource);
    }
    assert!(shop.runs(running) && shop.sched.is_claimed(Light));
    let picture = shop.one(0, &[Light], 1);
    let render = shop.one(0, &[Disk, Gpu, Encode], 1);
    let others = [shop.one(0, &[Encode], 1), shop.one(0, &[Disk], 1)];
    assert_eq!(others.map(|id| shop.runs(id)), [true, true], "kept for a render that can't begin");
    shop.finish();
    assert_eq!([picture, render].map(|id| shop.began(id)), [None, None]);
    shop.sched.unclaim(Gpu);
    shop.look();
    assert!(!shop.runs(render), "claimed twice, let go of once");
    shop.sched.unclaim(Gpu);
    shop.sched.unclaim(Light);
    shop.look();
    assert!(shop.runs(render) && shop.runs(picture));
}

/// A step that needs what this computer hasn't never begins, and keeps
/// nothing from the others.
#[test]
fn a_step_for_a_missing_graphics_card_holds_nothing_back() {
    let mut shop = Shop::new(Limits::of(4, false), 1);
    let speech = shop.one(0, &[Disk, Gpu], 1);
    let erase = shop.one(0, &[Disk], 1);
    assert_eq!((shop.runs(speech), shop.runs(erase)), (false, true));
}

/// A job its queue refuses (another writes its file) is passed over, keeping
/// nothing from any queue, and asked about again at the queue's next look
/// (`Sched::start`).
#[test]
fn a_job_its_queue_refuses_is_passed_over_and_asked_again() {
    let mut sched = Sched::new(small());
    let [videos, others] = [0; 2].map(|_| sched.lane(None));
    for lane in [videos, others] {
        sched.open(lane, true);
    }
    let encode = || Step::needing(&[Encode]);
    let [refused, next] = [0; 2].map(|_| sched.add(videos, Class::Asked, encode()));
    let other = sched.add(others, Class::Asked, encode());
    let begun = |looked: Looked| looked.begun.map(|b| (b.run, b.id));
    let looked = sched.start(others, |_| true);
    assert!(looked.begun.is_none() && !looked.changed, "theirs was asked first");
    let looked = sched.start(videos, |_| false);
    assert!(looked.begun.is_none() && looked.changed, "the other queue isn't told it may begin");
    let looked = sched.start(videos, |_| false);
    assert!(!looked.changed, "refused as before: nothing new for the other queue");
    let (run, id) = begun(sched.start(others, |_| true)).expect("kept for jobs that were refused");
    assert_eq!(id, other);
    sched.ended(run);
    sched.done(other);
    let mut asked = Vec::new();
    let looked = sched.start(videos, |id| {
        asked.push(id);
        id == next
    });
    assert_eq!((begun(looked).map(|(_, id)| id), &asked[..]), (Some(next), &[refused, next][..]));
    assert_eq!(sched.waiting(videos), [refused], "it keeps its place");
}

/// A job its queue refused and then has no place for is what waits for one
/// again, so a job of its queue behind it keeps nothing more: the other
/// queues are told (`Looked::changed`), and what it kept is used at once, not
/// at the next change.
#[test]
fn what_was_kept_behind_a_refused_job_is_used_once_that_waits_again() {
    let mut shop = Shop::with_places(small(), 4, Some(1));
    let (other, queue) = (0, 1);
    shop.one(2, &[Encode], 10);
    shop.one(3, &[Gpu], 1);
    let refused = shop.one(queue, &[Gpu], 1);
    shop.refuses.insert(refused);
    let encode = shop.one(queue, &[Encode], 10);
    let behind = shop.one(queue, &[Disk], 1);
    shop.step();
    let erase = shop.one(other, &[Disk], 1);
    assert!(!shop.runs(erase), "nothing was kept for the job asked before it");
    shop.step();
    assert!(shop.runs(encode) && !shop.runs(behind));
    assert!(shop.runs(erase), "it sleeps, and the disk is free");
}

/// A step begun takes what it needs from those asked before it too, which may
/// keep something else now: the queues that looked already look again
/// (`Looked::changed`). Here a whole video, asked first, comes to be next for a
/// place among those ready, so another's no longer keeps the network.
#[test]
fn what_a_step_begun_changes_for_those_before_it_is_seen_by_every_queue() {
    let mut shop = Shop::with_places(small(), 4, Some(1));
    shop.one(0, &[Light], 100);
    shop.sched.claim(Net);
    let mut asked = |lane, step: Step| shop.ask(lane, Class::Asked, [(step, 10)]);
    asked(0, Step::needing(&[]).holding_ready());
    asked(0, Step::needing(&[Net, Bulk]).holding_ready());
    let whole = asked(3, Step::needing(&[Net, Bulk]));
    let audio = asked(2, Step::needing(&[Net]).holding_ready());
    let section = asked(1, Step::needing(&[Net]));
    shop.sched.unclaim(Net);
    shop.look();
    assert_eq!([whole, audio, section].map(|id| shop.runs(id)), [false, true, true]);
}

/// A queue not started, or closed, begins nothing and keeps nothing from the
/// others; and one runs no more jobs at once than it has places
/// (`Sched::open`, `Sched::lane`).
#[test]
fn a_queue_not_open_holds_nothing_back_and_one_open_keeps_to_its_places() {
    let mut sched = Sched::new(small());
    let [shut, open] = [0; 2].map(|_| sched.lane(Some(1)));
    sched.open(open, true);
    sched.add(shut, Class::Asked, Step::needing(&[Encode]));
    let [first, second] = [Encode, Disk].map(|need| sched.add(open, Class::Asked, Step::needing(&[need])));
    assert!(sched.start(shut, |_| true).begun.is_none());
    let begun = sched.start(open, |_| true).begun.expect("kept for a queue that isn't open");
    assert_eq!(begun.id, first);
    assert!(sched.start(open, |_| true).begun.is_none(), "two at once in one place");
    sched.ended(begun.run);
    assert_eq!(sched.running(open), [first], "between its steps it's still the one running");
    sched.done(first);
    assert_eq!(sched.start(open, |_| true).begun.map(|b| b.id), Some(second));
}

/// A place among those ready can't be needed as other things are: it would
/// be waited for while it's held (module doc: "a job that holds it never
/// needs it, or anything before it in the order, again").
#[test]
fn a_job_never_waits_for_a_second_place_among_those_ready() {
    let mut shop = Shop::new(small(), 1);
    let step = || (Step::needing(&[Net]).holding_ready(), 1);
    let ids = [0; 3].map(|lane| shop.ask(lane, Class::Asked, [step(), step(), step()]));
    assert_eq!(shop.sched.taken().get(&Ready), Some(&2));
    shop.finish();
    assert_eq!(shop.over.len(), ids.len(), "two that each held a place waited for another");
}

/// Nor may it go on to need what comes before that place in the order: it
/// would keep its place from the step it waits for (`Sched::go_on`).
#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "a job with audio ready goes on to [Bulk]")]
fn a_job_with_audio_ready_never_goes_on_to_a_whole_download() {
    let mut shop = Shop::new(small(), 1);
    shop.ask(0, Class::Asked, [(Step::needing(&[Net]).holding_ready(), 1), (Step::needing(&[Bulk]), 1)]);
    shop.finish();
}
