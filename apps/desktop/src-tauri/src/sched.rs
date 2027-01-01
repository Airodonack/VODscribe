//! Which work goes next, for every queue at once: each job's step names the
//! resources it needs, and the earliest asked whose resources are all free
//! begins. Decisions only: it starts no thread, takes no lock and reads no
//! clock. What runs the steps (jobs.rs) asks it what may begin (`start`),
//! and tells it when a step is over (`ended`).
//!
//! A job is a list of steps, one known at a time: its queue finds the next
//! from the library once one is over (`go_on`), so none is written down to go
//! stale. A step takes all it needs at once, or waits holding nothing;
//! between steps a job holds nothing but its audio's place among those ready
//! (`Resource::Ready`).
//!
//! **The order.** By class, then by when it was asked (`Db::ask` keeps the
//! same order in the library). A step that can't begin may keep later ones
//! from what it's next for: its resources are gone through in `Resource`'s
//! order, and if it's the first waiting for the one it lacks, the free ones
//! before that are kept for it. So a whole video waiting for its turn at
//! `Bulk` keeps nothing from the sections behind it.
//!
//! **Nothing waits forever** but for more urgent work that never stops
//! coming. The step asked first in its class is first in line for whatever
//! it lacks, so each thing it needs is its as it comes free, and stays so.
//! Keeping only the one resource a step is short of wouldn't do: a render
//! that needs both the graphics card and the encoder would never begin
//! between speech on the one and clips on the other, taking turns.
//!
//! **Nothing waits in a circle.** What's kept for a waiting step is always
//! before, in the one order, what it waits for. The one resource a job holds
//! between its steps is `Ready`, and a job that holds it never needs it, or
//! anything before it in the order, again (`Sched::go_on`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// What a step needs one of. In the order a waiting step comes to be next
/// for them: what a few steps hold for long, then `Ready`, then what a job
/// that holds `Ready` may need. (With `Ready` before `Bulk`, a whole
/// transcription waiting for the download of another would keep the last
/// place from every short one behind it.)
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Resource {
    /// Pictures made in the background.
    Light,
    /// Erasing, unpacking, copying whole videos.
    Disk,
    /// A whole video's download, or another as long.
    Bulk,
    /// A place for audio downloaded and not yet transcribed. Never among a
    /// step's needs: a job takes one with its download and holds it till
    /// it's done (`Step::holding_ready`).
    Ready,
    /// One of a queue's own places, if it has a number of them (`Sched::lane`).
    Line(Lane),
    /// Any download from a site.
    Net,
    /// The graphics card.
    Gpu,
    /// An encode.
    Encode,
    /// The processor, for work that takes all of it.
    Cpu,
}

/// How many of each resource there are.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits {
    pub(crate) cpu: usize,
    pub(crate) gpu: usize,
}

impl Limits {
    /// Those of a computer with `cores`, and a graphics card work can run on
    /// (`gpu`) or none.
    pub(crate) fn of(cores: usize, gpu: bool) -> Self {
        Limits { cpu: if cores < 8 { 1 } else { 2 }, gpu: gpu.into() }
    }
}

/// How soon a job goes, before when it was asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Class {
    /// Someone waits on it now: a clip being dragged out, the footage of an
    /// edit playing.
    Urgent,
    /// Asked for.
    Asked,
    /// Nobody asked: pictures for later.
    Background,
}

/// What a step makes that another job may need too: one step makes it for both.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Makes {
    /// All of a VOD's video.
    Video(i64),
    /// A section of a VOD: the stretch `asked` for, and the longer one it
    /// can play once it's in.
    Footage { vod: i64, asked: (f64, f64), plays: (f64, f64) },
}

impl Makes {
    /// Whether this has all that `other` was asked for. Sections are rarely
    /// the same (each is a little longer than its own stretch), so a clip
    /// inside the one downloading for an edit is told by its stretch.
    fn has(&self, other: &Makes) -> bool {
        match (self, other) {
            (Makes::Video(a), Makes::Video(b)) => a == b,
            (Makes::Footage { vod, plays, .. }, Makes::Footage { vod: other, asked, .. }) => {
                vod == other && plays.0 <= asked.0 && plays.1 >= asked.1
            }
            _ => false,
        }
    }
}

/// One step of a job.
#[derive(Clone, Debug, Default)]
pub(crate) struct Step {
    needs: Vec<Resource>,
    holds_ready: bool,
    makes: Option<Makes>,
}

impl Step {
    /// A step that needs one of each of `needs` while it runs.
    pub(crate) fn needing(needs: &[Resource]) -> Self {
        debug_assert!(!needs.contains(&Resource::Ready), "a place among those ready is held, not needed");
        let needs = needs.iter().copied().filter(|&r| r != Resource::Ready).collect();
        Step { needs, ..Step::default() }
    }

    /// And a place among those ready, which its job holds from now till it's done.
    pub(crate) fn holding_ready(self) -> Self {
        Step { holds_ready: true, ..self }
    }

    /// And that makes `makes`, for every job that waits for it.
    pub(crate) fn making(self, makes: Makes) -> Self {
        Step { makes: Some(makes), ..self }
    }
}

/// A queue's jobs (`Sched::lane`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Lane(usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct JobId(u64);

/// A step running, for one job or several.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct RunId(u64);

/// What stopping a job came to (`Sched::stop`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Stopped {
    /// No step of its was running: there's nothing to stop.
    Idle,
    /// Its step is told to stop; the job is over once that has ended.
    Ending,
    /// Its step goes on for others, and the job is over now.
    Shared,
}

/// A step begun (`Sched::start`).
pub(crate) struct Begun {
    pub(crate) run: RunId,
    /// The job it began for.
    pub(crate) id: JobId,
    /// Tells it to stop. The step's own, not the job's: other jobs may come
    /// to wait for the step, and it goes on for them.
    pub(crate) stop: Arc<AtomicBool>,
}

/// What a queue's look for a step to begin came to (`Sched::start`).
#[derive(Default)]
pub(crate) struct Looked {
    pub(crate) begun: Option<Begun>,
    /// The queues, this one or others, of which a job now waits for a step
    /// running for another: it's begun, for whoever lists their jobs. A queue
    /// with one looks again itself too.
    pub(crate) joined: BTreeSet<Lane>,
    /// Something is in use now, or kept for a job waiting, that wasn't, or no
    /// longer is: a job began or joined another's step, was refused, or isn't
    /// refused any more. The other queues are to look again, as after any
    /// change: what one of them passed over may begin now.
    pub(crate) changed: bool,
}

struct Queue {
    places: Option<usize>,
    /// Its steps can begin: something runs them.
    open: bool,
}

struct Job {
    lane: Lane,
    class: Class,
    /// When it was asked, on one counter for every queue.
    at: i64,
    step: Step,
    state: State,
    /// It has a place among those ready.
    holds_ready: bool,
    /// Its queue said it can't begin yet when last asked (`Sched::start`).
    refused: bool,
    /// Stopped with its step going on for others, or that ended stopped.
    stopped: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Waiting,
    Running(RunId),
    /// Its step is over, and the next isn't known yet.
    Between,
}

struct Run {
    uses: Vec<Resource>,
    makes: Option<Makes>,
    jobs: Vec<JobId>,
    /// Told to stop, or all but over: nothing joins it.
    stop: Arc<AtomicBool>,
}

impl Run {
    fn is_stopping(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

/// What a waiting step can do now (`Sched::look`).
enum Look {
    /// Nothing, nor is it next for anything.
    Out,
    /// Wait for the step running that makes what it would.
    Join(RunId),
    /// Nothing yet: it `lacks` one, and is next for the free ones before it.
    Behind { free: Vec<Resource>, lacks: Resource },
    /// Begin, with these.
    Free(Vec<Resource>),
}

type Taken = BTreeMap<Resource, usize>;

pub(crate) struct Sched {
    limits: Limits,
    lanes: Vec<Queue>,
    jobs: BTreeMap<JobId, Job>,
    runs: BTreeMap<RunId, Run>,
    /// How many claims there are on each resource (`claim`).
    claims: Taken,
    last_at: i64,
    last_id: u64,
}

impl Sched {
    pub(crate) fn new(limits: Limits) -> Self {
        Sched {
            limits,
            lanes: Vec::new(),
            jobs: BTreeMap::new(),
            runs: BTreeMap::new(),
            claims: Taken::new(),
            last_at: 0,
            last_id: 0,
        }
    }

    /// A new queue; none of its jobs begins till it's opened. At most
    /// `places` of its steps run at once, if it says; a job waiting for
    /// something else may then keep one of them, so a queue whose jobs need
    /// what others do says none, and what they need sets how many run.
    pub(crate) fn lane(&mut self, places: Option<usize>) -> Lane {
        self.lanes.push(Queue { places, open: false });
        Lane(self.lanes.len() - 1)
    }

    /// Lets the jobs of `lane` begin, or no more of them. One that can't
    /// begin its jobs keeps nothing from the others.
    pub(crate) fn open(&mut self, lane: Lane, open: bool) {
        self.lanes[lane.0].open = open;
    }

    pub(crate) fn is_open(&self, lane: Lane) -> bool {
        self.lanes[lane.0].open
    }

    /// Adds a job to `lane`, asked for now.
    pub(crate) fn add(&mut self, lane: Lane, class: Class, step: Step) -> JobId {
        self.last_at += 1;
        let id = JobId(self.next_id());
        let (at, state) = (self.last_at, State::Waiting);
        self.jobs.insert(id, Job { lane, class, at, step, state, holds_ready: false, refused: false, stopped: false });
        id
    }

    /// Puts job `id` before every other of its queue's, as `Db::ask_first` does.
    pub(crate) fn put_first(&mut self, id: JobId) {
        let Some(lane) = self.jobs.get(&id).map(|j| j.lane) else { return };
        let others = self.jobs.iter().filter(|&(&other, j)| other != id && j.lane == lane);
        if let Some(first) = others.map(|(_, j)| j.at).min()
            && let Some(job) = self.jobs.get_mut(&id)
        {
            job.at = first - 1;
        }
    }

    /// Puts `jobs` in this order, in the places they have between them; the
    /// others keep theirs, as `Db::reorder_asked` has it.
    pub(crate) fn reorder(&mut self, jobs: &[JobId]) {
        let mut places: Vec<i64> = jobs.iter().filter_map(|id| self.jobs.get(id)).map(|j| j.at).collect();
        places.sort_unstable();
        let mut places = places.into_iter();
        for id in jobs {
            if let Some(job) = self.jobs.get_mut(id)
                && let Some(at) = places.next()
            {
                job.at = at;
            }
        }
    }

    /// The jobs of `lane` whose step waits, in their order.
    pub(crate) fn waiting(&self, lane: Lane) -> Vec<JobId> {
        self.in_order(|j| j.lane == lane && j.state == State::Waiting)
    }

    /// Those of `lane` whose step is over: each goes on (`go_on`) or is done
    /// (`done`), as its queue says.
    pub(crate) fn over(&self, lane: Lane) -> Vec<JobId> {
        self.in_order(|j| j.lane == lane && j.state == State::Between)
    }

    /// Whether job `id` waits, or has begun and isn't stopped.
    pub(crate) fn goes_on(&self, id: JobId) -> bool {
        self.jobs.get(&id).is_some_and(|job| match job.state {
            State::Waiting => true,
            State::Running(run) => self.runs.get(&run).is_some_and(|r| !r.is_stopping()),
            State::Between => !job.stopped,
        })
    }

    /// Those begun: with a step running, or between two.
    pub(crate) fn running(&self, lane: Lane) -> Vec<JobId> {
        self.in_order(|j| j.lane == lane && j.state != State::Waiting)
    }

    fn in_order(&self, which: impl Fn(&Job) -> bool) -> Vec<JobId> {
        let mut found: Vec<_> = self.jobs.iter().filter(|(_, j)| which(j)).collect();
        found.sort_by_key(|&(&id, j)| (j.class, j.at, id));
        found.into_iter().map(|(&id, _)| id).collect()
    }

    /// Begins the first step of `lane` that may. Those before it in other
    /// queues that may begin too keep what they need, for when their queue
    /// looks; so does the next of this queue's, which needs a thread free to
    /// begin it. `begin` has the queue's own say (a file another writes): one
    /// it refuses is passed over, keeping nothing, till the queue looks again.
    /// Every job that waits for what a step running makes joins it.
    pub(crate) fn start(&mut self, lane: Lane, mut begin: impl FnMut(JobId) -> bool) -> Looked {
        let ours = self.jobs.iter_mut().filter(|(_, j)| j.lane == lane);
        let refused: BTreeSet<JobId> =
            ours.filter_map(|(&id, j)| std::mem::take(&mut j.refused).then_some(id)).collect();
        let mut looked = Looked::default();
        let (mut taken, mut lacked) = (self.taken(), BTreeSet::new());
        let mut waiting = self.in_order(|j| j.state == State::Waiting).into_iter();
        while let Some(id) = waiting.next() {
            let job = &self.jobs[&id];
            let (of, makes) = (job.lane, job.step.makes.is_some());
            match self.look(job, &taken) {
                Look::Out => {}
                Look::Join(run) => {
                    if self.join(id, run) {
                        take(&mut taken, &[Resource::Ready]);
                    }
                    looked.joined.insert(of);
                    looked.changed = true;
                }
                Look::Behind { free, lacks } => {
                    if lacked.insert(lacks) {
                        take(&mut taken, &free);
                    }
                }
                Look::Free(needs) if of != lane || looked.begun.is_some() => take(&mut taken, &needs),
                Look::Free(needs) => {
                    if begin(id) {
                        looked.begun = Some(self.run(id, needs));
                        if !makes {
                            break;
                        }
                        // What it makes may be waited for already, by one
                        // passed over too: all are gone through again, to
                        // join it now. Nothing may look again till it's over.
                        (taken, lacked) = (self.taken(), BTreeSet::new());
                        waiting = self.in_order(|j| j.state == State::Waiting).into_iter();
                    } else if let Some(job) = self.jobs.get_mut(&id) {
                        job.refused = true;
                        // Only the first time: two queues that each refuse
                        // one would wake each other for good.
                        looked.changed |= !refused.contains(&id);
                    }
                }
            }
        }
        // What a step begun took, those before it may have had free. And one
        // refused keeps nothing, so one that isn't any more does again.
        looked.changed |= looked.begun.is_some() || refused.iter().any(|id| !self.jobs[id].refused);
        looked
    }

    /// What `job`, waiting, can do with what's left of the resources once
    /// those `taken` (in use, or kept for the ones before it) are.
    fn look(&self, job: &Job, taken: &Taken) -> Look {
        if !self.is_open(job.lane) {
            return Look::Out;
        }
        let is_free = |r: Resource| taken.get(&r).copied().unwrap_or(0) < self.limit(r) + extra(r, job.class);
        let place = job.step.holds_ready && !job.holds_ready;
        if let Some(makes) = &job.step.makes {
            let mut same = self.runs.iter().filter(|(_, r)| r.makes.is_some_and(|m| m.has(makes))).peekable();
            if same.peek().is_some() {
                // One stopping makes nothing, but may still write its files:
                // the step waits for it to end, then runs itself.
                let going = same.find(|(_, r)| !r.is_stopping()).map(|(&id, _)| id);
                let going = going.filter(|_| !place || is_free(Resource::Ready));
                return going.map_or(Look::Out, Look::Join);
            }
        }
        // Refused a step of its own: it may still have joined another's.
        if job.refused {
            return Look::Out;
        }
        let mut needs = job.step.needs.clone();
        needs.extend(self.lanes[job.lane.0].places.map(|_| Resource::Line(job.lane)));
        if place {
            needs.push(Resource::Ready);
        }
        needs.sort_unstable();
        needs.dedup();
        // There's no saying how long: it's next for nothing meanwhile.
        if needs.iter().any(|&r| self.limit(r) == 0 || self.is_claimed(r)) {
            return Look::Out;
        }
        match needs.iter().position(|&r| !is_free(r)) {
            None => Look::Free(needs),
            Some(at) => {
                let lacks = needs[at];
                needs.truncate(at);
                Look::Behind { free: needs, lacks }
            }
        }
    }

    fn run(&mut self, id: JobId, mut needs: Vec<Resource>) -> Begun {
        let run = RunId(self.next_id());
        let mut makes = None;
        if let Some(job) = self.jobs.get_mut(&id) {
            job.state = State::Running(run);
            // The job's, not the step's.
            job.holds_ready |= needs.contains(&Resource::Ready);
            makes = job.step.makes;
        }
        needs.retain(|&r| r != Resource::Ready);
        let stop = Arc::new(AtomicBool::new(false));
        self.runs.insert(run, Run { uses: needs, makes, jobs: vec![id], stop: stop.clone() });
        Begun { run, id, stop }
    }

    /// Has job `id` wait for `run`; whether it took a place among those ready.
    fn join(&mut self, id: JobId, run: RunId) -> bool {
        let (Some(job), Some(joined)) = (self.jobs.get_mut(&id), self.runs.get_mut(&run)) else { return false };
        joined.jobs.push(id);
        job.state = State::Running(run);
        let took = job.step.holds_ready && !job.holds_ready;
        job.holds_ready |= took;
        took
    }

    /// Step `run` is over, however it ended, and so it is for every job it
    /// was for, in whichever queue (`over`).
    pub(crate) fn ended(&mut self, run: RunId) {
        let Some(run) = self.runs.remove(&run) else { return };
        for id in &run.jobs {
            if let Some(job) = self.jobs.get_mut(id) {
                job.state = State::Between;
                job.stopped |= run.is_stopping();
            }
        }
    }

    /// Job `id`, its step over, waits for its next, at the place it was asked.
    /// One that holds a place among those ready may need only what comes
    /// after that in the order: waiting for more, it would keep the place from
    /// the very step it waits for. It loses the place if it does.
    pub(crate) fn go_on(&mut self, id: JobId, step: Step) {
        if let Some(job) = self.jobs.get_mut(&id)
            && job.state == State::Between
        {
            let waits_back = job.holds_ready && step.needs.iter().any(|&r| r < Resource::Ready);
            debug_assert!(!waits_back, "a job with audio ready goes on to {:?}", step.needs);
            job.holds_ready &= !waits_back;
            (job.step, job.state) = (step, State::Waiting);
        }
    }

    /// Job `id` is over, or taken out: what it held is let go of. A step it
    /// alone was running is told to stop, and holds its own till it's `ended`.
    pub(crate) fn done(&mut self, id: JobId) {
        self.stop(id);
        self.jobs.remove(&id);
        for run in self.runs.values_mut() {
            run.jobs.retain(|&j| j != id);
        }
    }

    /// Stops job `id`: its step too, unless another job waits for what it makes.
    pub(crate) fn stop(&mut self, id: JobId) -> Stopped {
        let Some(job) = self.jobs.get_mut(&id) else { return Stopped::Idle };
        let run = match job.state {
            State::Waiting => return Stopped::Idle,
            State::Between => {
                job.stopped = true;
                return Stopped::Idle;
            }
            State::Running(run) => self.runs.get_mut(&run),
        };
        let Some(run) = run else { return Stopped::Idle };
        if run.jobs.len() > 1 {
            run.jobs.retain(|&j| j != id);
            (job.state, job.stopped) = (State::Between, true);
            return Stopped::Shared;
        }
        run.stop.store(true, Ordering::Relaxed);
        Stopped::Ending
    }

    /// Keeps `resource` for work that's never a job (the player, an edit's
    /// preview): no step that needs it begins till it's let go of
    /// (`unclaim`) as many times. What runs on it goes on, and may ask
    /// whether to pause (`is_claimed`). The queues are to look again after
    /// either: what a step now barred kept is free.
    pub(crate) fn claim(&mut self, resource: Resource) {
        *self.claims.entry(resource).or_default() += 1;
    }

    pub(crate) fn unclaim(&mut self, resource: Resource) {
        if let Some(claims) = self.claims.get_mut(&resource) {
            *claims -= 1;
            if *claims == 0 {
                self.claims.remove(&resource);
            }
        }
    }

    pub(crate) fn is_claimed(&self, resource: Resource) -> bool {
        self.claims.contains_key(&resource)
    }

    fn limit(&self, resource: Resource) -> usize {
        match resource {
            Resource::Line(lane) => self.lanes[lane.0].places.unwrap_or(usize::MAX),
            Resource::Cpu => self.limits.cpu,
            Resource::Gpu => self.limits.gpu,
            Resource::Ready | Resource::Net => 2,
            Resource::Light | Resource::Disk | Resource::Bulk | Resource::Encode => 1,
        }
    }

    /// How many of each resource are in use: by the steps running, and by
    /// the jobs with a place among those ready.
    fn taken(&self) -> Taken {
        let mut taken = Taken::new();
        for run in self.runs.values() {
            take(&mut taken, &run.uses);
        }
        let ready = self.jobs.values().filter(|j| j.holds_ready).count();
        if ready > 0 {
            taken.insert(Resource::Ready, ready);
        }
        taken
    }

    fn next_id(&mut self) -> u64 {
        self.last_id += 1;
        self.last_id
    }
}

/// How many more of `resource` a job of `class` may have than there are. A
/// clip being dragged out is encoded beside the encode running, rather than
/// after it; that takes the processor beside it too, or on a computer with
/// one place there the clip would wait all the same.
fn extra(resource: Resource, class: Class) -> usize {
    (class == Class::Urgent && matches!(resource, Resource::Encode | Resource::Cpu)).into()
}

fn take(taken: &mut Taken, resources: &[Resource]) {
    for &resource in resources {
        *taken.entry(resource).or_default() += 1;
    }
}

#[cfg(test)]
mod tests;
