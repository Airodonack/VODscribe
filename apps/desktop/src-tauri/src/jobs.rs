//! Work done one job at a time, in the order asked, on a thread of its own:
//! clips cut (clips.rs), edits rendered (edits.rs), videos downloaded
//! (videos.rs), storyboards made (storyboards.rs). A queue keeps what's
//! waiting and what's running with its stop, so a job can be taken out
//! before its turn, or stopped during it, or put in another order; and it
//! says when what it holds changes (`watch`), for the list of jobs the
//! library shows (job_list.rs). Which job goes next is the scheduler's to
//! say (sched.rs): a job is one step there, which needs its queue's one
//! place, or on a scheduler queues share, what the queue says (`Jobs::on`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use anyhow::Result;
use tauri::Manager;
use vodscribe_core::db::Db;

use crate::{AppHandle, AppState};

use crate::sched::{Begun, Class, JobId, Lane, Limits, RunId, Sched, Step, Stopped};

/// What queues ask which of their jobs goes next (sched.rs), and what wakes
/// them when that may have changed. Taken after the library's lock, never
/// before it.
pub(crate) struct Scheduler {
    sched: Mutex<Sched>,
    changed: Condvar,
    /// What's told of each queue's changes, for those another queue makes.
    watchers: Mutex<BTreeMap<Lane, Watcher>>,
}

impl Scheduler {
    pub(crate) fn new(limits: Limits) -> Arc<Self> {
        Arc::new(Scheduler {
            sched: Mutex::new(Sched::new(limits)),
            changed: Condvar::new(),
            watchers: Mutex::default(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Sched> {
        locked(&self.sched)
    }

    /// Tells what watches each of `lanes`. With the scheduler let go of.
    fn tell(&self, lanes: &BTreeSet<Lane>) {
        let watchers = locked(&self.watchers).clone();
        for watcher in lanes.iter().filter_map(|lane| watchers.get(lane)) {
            tell(watcher);
        }
    }
}

/// `mutex`, though a thread panicked holding it: one queue's bug mustn't stop
/// them all. What it guards is whole all the same: a queue's own closures are
/// called before a change to it or after, never halfway.
fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A job, waiting or running.
struct Held<J> {
    id: JobId,
    job: J,
}

/// A queue's jobs, as the scheduler knows them. Locked only while the
/// scheduler is (`Jobs::lock`), so the two always hold the same ones.
type Line<J> = Arc<Mutex<Vec<Held<J>>>>;

/// What's told of each change to a queue (`Jobs::watch`).
type Watcher = Arc<OnceLock<Box<dyn Fn() + Send + Sync>>>;

pub(crate) struct Jobs<J> {
    on: Arc<Scheduler>,
    lane: Lane,
    line: Line<J>,
    /// What a job needs, asked as it's added (`on`).
    step: Box<dyn Fn(&J) -> Step + Send + Sync>,
    started: AtomicBool,
    watcher: Watcher,
    /// Its thread, for `close` to wait for.
    #[cfg(test)]
    thread: std::sync::Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl<J: Clone + Send + 'static> Jobs<J> {
    /// A queue that waits for no other's jobs, one at a time.
    pub(crate) fn new() -> Self {
        // Its jobs need only its own place: what the computer has doesn't matter.
        Self::on(&Scheduler::new(Limits::of(1, false)), Some(1), |_| Step::default())
    }

    /// A queue on `scheduler`, with `places` as in `Sched::lane`. `step` says
    /// what a job needs, from the job alone: its caller may hold the
    /// library's lock. Its one thread runs one step at a time. A job that
    /// another queue's step makes what it needs for never runs here: it's
    /// over when that step is.
    fn on(
        scheduler: &Arc<Scheduler>,
        places: Option<usize>,
        step: impl Fn(&J) -> Step + Send + Sync + 'static,
    ) -> Self {
        let lane = scheduler.lock().lane(places);
        let watcher = Watcher::default();
        locked(&scheduler.watchers).insert(lane, watcher.clone());
        Jobs {
            on: scheduler.clone(),
            lane,
            line: Arc::default(),
            step: Box::new(step),
            started: AtomicBool::new(false),
            watcher,
            #[cfg(test)]
            thread: Mutex::default(),
        }
    }

    /// The scheduler, then the queue's jobs.
    fn lock(&self) -> (MutexGuard<'_, Sched>, MutexGuard<'_, Vec<Held<J>>>) {
        let sched = self.on.lock();
        let line = locked(&self.line);
        (sched, line)
    }

    /// Calls `changed` after each change to what's waiting or running: a job
    /// added, taken out, begun, ended or moved. With the queue let go of, so
    /// it may read it; it shouldn't wait on anything a caller may hold (the
    /// library's lock): job_list.rs only sends word to a thread of its own.
    pub(crate) fn watch(&self, changed: impl Fn() + Send + Sync + 'static) {
        let _ = self.watcher.set(Box::new(changed));
    }

    fn changed(&self) {
        tell(&self.watcher);
    }

    /// Adds `job` last to those waiting, the locks held.
    fn add(&self, sched: &mut Sched, line: &mut Vec<Held<J>>, job: J) -> JobId {
        let id = sched.add(self.lane, Class::Asked, (self.step)(&job));
        line.push(Held { id, job });
        id
    }

    /// Adds `job` last.
    pub(crate) fn push(&self, job: J) {
        let (mut sched, mut line) = self.lock();
        self.add(&mut sched, &mut line, job);
        drop((line, sched));
        self.on.changed.notify_all();
        self.changed();
    }

    /// Adds `job` last unless one `same` finds is waiting already; whether it did.
    pub(crate) fn push_once(&self, job: J, same: impl Fn(&J) -> bool) -> bool {
        let (mut sched, mut line) = self.lock();
        if find(&line, &sched.waiting(self.lane), same).is_some() {
            return false;
        }
        self.add(&mut sched, &mut line, job);
        drop((line, sched));
        self.on.changed.notify_all();
        self.changed();
        true
    }

    /// Adds `job` last unless one `same` finds is waiting or running (and not
    /// stopped); whether it did.
    pub(crate) fn push_new(&self, job: J, same: impl Fn(&J) -> bool) -> bool {
        let (mut sched, mut line) = self.lock();
        if is_wanted(&sched, &line, same) {
            return false;
        }
        self.add(&mut sched, &mut line, job);
        drop((line, sched));
        self.on.changed.notify_all();
        self.changed();
        true
    }

    /// Puts `job` first: the one `same` finds waiting is moved there, or
    /// `job` is added there unless one is running (and not stopped: one being
    /// stopped is ending, and a job asked for now is a new one, such as a
    /// clip given a deleted one's id while its cut winds down); whether it
    /// was added.
    pub(crate) fn push_front(&self, job: J, same: impl Fn(&J) -> bool) -> bool {
        let (mut sched, mut line) = self.lock();
        let waiting = find(&line, &sched.waiting(self.lane), &same).map(|held| held.id);
        if waiting.is_none() && is_wanted(&sched, &line, &same) {
            return false;
        }
        let first = waiting.unwrap_or_else(|| self.add(&mut sched, &mut line, job));
        sched.put_first(first);
        drop((line, sched));
        self.on.changed.notify_all();
        self.changed();
        waiting.is_none()
    }

    /// Takes the jobs `which` finds out of those waiting, and returns them.
    pub(crate) fn take_waiting(&self, which: impl Fn(&J) -> bool) -> Vec<J> {
        let (mut sched, mut line) = self.lock();
        let mut taken = Vec::new();
        for id in sched.waiting(self.lane) {
            if let Some(at) = line.iter().position(|held| held.id == id && which(&held.job)) {
                taken.push(line.remove(at).job);
                sched.done(id);
            }
        }
        drop((line, sched));
        if !taken.is_empty() {
            self.on.changed.notify_all();
            self.changed();
        }
        taken
    }

    /// Puts the jobs waiting that `order` names in its order, in the places
    /// they hold among those waiting; the others (added since the order was
    /// read) keep theirs. The one running is begun, and stays.
    pub(crate) fn reorder<K: PartialEq>(&self, order: &[K], key: impl Fn(&J) -> K) {
        let (mut sched, line) = self.lock();
        let rank = |j: &J| order.iter().position(|k| *k == key(j));
        let waiting = sched.waiting(self.lane);
        let ranked = in_line(&line, &waiting).filter_map(|held| Some((rank(&held.job)?, held.id)));
        let mut ranked: Vec<(usize, JobId)> = ranked.collect();
        let moved = !ranked.is_sorted_by_key(|&(rank, _)| rank);
        ranked.sort_by_key(|&(rank, _)| rank);
        let named: Vec<JobId> = ranked.into_iter().map(|(_, id)| id).collect();
        sched.reorder(&named);
        drop((line, sched));
        if moved {
            self.on.changed.notify_all();
            self.changed();
        }
    }

    /// Whether a job `which` finds is waiting.
    pub(crate) fn is_waiting(&self, which: impl Fn(&J) -> bool) -> bool {
        let (sched, line) = self.lock();
        find(&line, &sched.waiting(self.lane), which).is_some()
    }

    /// Whether a job `which` finds is waiting, or running and not stopped: one
    /// that will still write what it makes.
    pub(crate) fn is_wanted(&self, which: impl Fn(&J) -> bool) -> bool {
        let (sched, line) = self.lock();
        is_wanted(&sched, &line, which)
    }

    /// Stops the job running if it's one `which` finds; whether it was.
    pub(crate) fn stop_running(&self, which: impl Fn(&J) -> bool) -> bool {
        self.stop_running_and_mark(which, |_| {})
    }

    /// Stops the job running if it's one `which` finds, and calls `mark`
    /// with it, under the queue's lock; whether it was. Its end (`run_ended`'s
    /// `ended`) comes after, never between: what `mark` notes, `ended` finds.
    pub(crate) fn stop_running_and_mark(&self, which: impl Fn(&J) -> bool, mark: impl FnOnce(&J)) -> bool {
        let (mut sched, line) = self.lock();
        let Some(held) = find(&line, &sched.running(self.lane), which) else { return false };
        let stopped = sched.stop(held.id);
        mark(&held.job);
        drop((line, sched));
        self.settle_if(stopped);
        true
    }

    /// A job whose step goes on for others is over already: its queue's to
    /// settle.
    fn settle_if(&self, stopped: Stopped) {
        if stopped == Stopped::Shared {
            self.on.changed.notify_all();
        }
    }

    /// Stops the job running if it's one `which` finds, and waits up to
    /// `timeout` for it to end; whether none is running now. None is left
    /// waiting either: a job may ask for itself again as it ends (a
    /// storyboard's, to let another go first). Not from a job.
    pub(crate) fn stop_and_wait(&self, which: impl Fn(&J) -> bool, timeout: std::time::Duration) -> bool {
        let deadline = std::time::Instant::now() + timeout;
        let (mut taken, mut sched) = (false, self.on.lock());
        let ended = loop {
            let mut line = locked(&self.line);
            for id in sched.waiting(self.lane) {
                if let Some(at) = line.iter().position(|held| held.id == id && which(&held.job)) {
                    line.remove(at);
                    sched.done(id);
                    taken = true;
                }
            }
            let Some(held) = find(&line, &sched.running(self.lane), &which) else { break true };
            let running = held.id;
            drop(line);
            self.settle_if(sched.stop(running));
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                break false;
            }
            sched = self.on.changed.wait_timeout(sched, left).unwrap_or_else(PoisonError::into_inner).0;
        };
        drop(sched);
        if taken {
            self.on.changed.notify_all();
            self.changed();
        }
        ended
    }

    /// The job running, if one is, and those waiting, in order.
    pub(crate) fn snapshot(&self) -> (Option<J>, Vec<J>) {
        let (sched, line) = self.lock();
        let (running, waiting) = (sched.running(self.lane), sched.waiting(self.lane));
        let running = in_line(&line, &running).next().map(|held| held.job.clone());
        (running, in_line(&line, &waiting).map(|held| held.job.clone()).collect())
    }

    /// Whether a job is waiting or running, one being stopped too.
    pub(crate) fn busy(&self) -> bool {
        let (sched, _line) = self.lock();
        !sched.running(self.lane).is_empty() || !sched.waiting(self.lane).is_empty()
    }

    /// The job running, then those waiting, in order.
    pub(crate) fn listed(&self) -> Vec<J> {
        let (running, waiting) = self.snapshot();
        running.into_iter().chain(waiting).collect()
    }

    /// Starts the thread (`name`) doing each job with `work`, given its stop.
    pub(crate) fn run(&self, name: &str, work: impl Fn(J, &AtomicBool) + Send + 'static) -> Result<()> {
        self.run_ended(name, work, |_| (), |_, ()| {})
    }

    /// As `run`, and as each job ends, asks `ended` about it under the
    /// queue's lock, as the job stops being the one running: a
    /// `stop_running_and_mark` comes wholly before that or finds no job. What
    /// `ended` says goes to `after_unlock`, once the lock is let go of, for
    /// work that takes other locks (the library's is taken before this one:
    /// `Cutter::stop_vod`).
    pub(crate) fn run_ended<T>(
        &self,
        name: &str,
        work: impl Fn(J, &AtomicBool) + Send + 'static,
        ended: impl Fn(&J) -> T + Send + 'static,
        after_unlock: impl Fn(J, T) + Send + 'static,
    ) -> Result<()> {
        self.run_with(name, |_| Some(()), || {}, move |job, (), stop| work(job, stop), ended, after_unlock)
    }

    /// As `run`, but a job begins only with what `take` gives it, under the
    /// queue's lock (a VOD's turn at its file: videos.rs `try_turn`): one it
    /// gives nothing is passed over, left waiting in its place, and the next
    /// taken, so it holds back none of the others. When none waiting can
    /// begin, `passed` is told, with the queue let go of, once each time the
    /// queue looks again; `wake` has it look again.
    pub(crate) fn run_when<G: Send + 'static>(
        &self,
        name: &str,
        take: impl Fn(&J) -> Option<G> + Send + 'static,
        passed: impl Fn() + Send + 'static,
        work: impl Fn(J, G, &AtomicBool) + Send + 'static,
    ) -> Result<()> {
        self.run_with(name, take, passed, work, |_| (), |_, ()| {})
    }

    /// Has the queue's thread look again for a job that can begin (`run_when`).
    pub(crate) fn wake(&self) {
        // Under the lock: a look under way finishes first, then hears this.
        let _sched = self.on.lock();
        self.on.changed.notify_all();
    }

    /// `run_ended` and `run_when` together.
    fn run_with<G: Send + 'static, T>(
        &self,
        name: &str,
        take: impl Fn(&J) -> Option<G> + Send + 'static,
        passed: impl Fn() + Send + 'static,
        work: impl Fn(J, G, &AtomicBool) + Send + 'static,
        ended: impl Fn(&J) -> T + Send + 'static,
        after_unlock: impl Fn(J, T) + Send + 'static,
    ) -> Result<()> {
        // A second thread would run two jobs at once, and `running` holds one.
        let again = self.started.swap(true, Ordering::Relaxed);
        debug_assert!(!again, "the {name} queue's thread was started twice");
        if again {
            return Ok(());
        }
        self.on.lock().open(self.lane, true);
        let runner = Runner { on: self.on.clone(), lane: self.lane, line: self.line.clone(), running: None };
        let watcher = self.watcher.clone();
        // (Not started, the runner goes with its closure, and closes the queue.)
        let thread = std::thread::Builder::new().name(name.into()).spawn(move || {
            crate::library::own_work();
            let mut runner = runner;
            loop {
                let over = match runner.next(&take, &passed, &ended) {
                    Next::Closed => return,
                    Next::Over(over) => over,
                    Next::Begun { job, given, stop } => {
                        tell(&watcher);
                        work(job, given, &stop);
                        runner.finish(&ended)
                    }
                };
                for (job, said) in over {
                    after_unlock(job, said);
                    tell(&watcher);
                }
            }
        })?;
        #[cfg(test)]
        {
            *self.thread.lock().unwrap() = Some(thread);
        }
        #[cfg(not(test))]
        drop(thread);
        Ok(())
    }

    /// Ends the queue for good: what's waiting is dropped, the job running
    /// is stopped, and its thread ends; returns once it has. For the tests'
    /// app (`testkit`), which ends with its test.
    #[cfg(test)]
    pub(crate) fn close(&self) {
        {
            let (mut sched, mut line) = self.lock();
            sched.open(self.lane, false);
            for id in sched.waiting(self.lane) {
                sched.done(id);
                line.retain(|held| held.id != id);
            }
            for held in line.iter() {
                sched.stop(held.id);
            }
        }
        self.on.changed.notify_all();
        if let Some(thread) = self.thread.lock().unwrap().take() {
            let _ = thread.join();
        }
    }
}

/// How long until what the library refused is written again, at least.
const AGAIN: Duration = Duration::from_secs(1);

/// Has `write` write how a job ended to the library, again and again till the
/// library takes it: with its disk full, or another program writing to it, it
/// refuses for a while, and what the job was of would say it's under way for
/// good, with no job left to end it. `write` looks each time whether there's
/// still something to write. In between, the library is let go of for at least
/// as long as a try held it. The first refusal goes to the log, as `what`.
/// Given up once the app quits, for the next start to take up.
pub(crate) fn till_taken(app: &AppHandle, what: &str, write: impl Fn(&Db) -> Result<()>) {
    let state = app.state::<AppState>();
    let mut said = false;
    loop {
        let db = state.db.lock().unwrap();
        let began = Instant::now();
        let Err(e) = write(&db) else { return };
        if db.writes_stopped() {
            return;
        }
        drop(db);
        if !said {
            eprintln!("{what}, written again till the library takes it: {e:#}");
            said = true;
        }
        // A test's app ends whatever its library still refuses.
        #[cfg(test)]
        if crate::testkit::ends(app) {
            return;
        }
        std::thread::sleep(began.elapsed().max(AGAIN));
    }
}

fn tell(watcher: &Watcher) {
    if let Some(changed) = watcher.get() {
        changed();
    }
}

/// A queue's thread: it begins its jobs, and settles those over.
struct Runner<J> {
    on: Arc<Scheduler>,
    lane: Lane,
    line: Line<J>,
    /// The step it's running.
    running: Option<RunId>,
}

/// What a queue's thread does next (`Runner::next`).
enum Next<J, G, T> {
    /// A job's step, with what `run_when`'s `take` gave it.
    Begun { job: J, given: G, stop: Arc<AtomicBool> },
    /// Tell of jobs over without a step of their own running here, each with
    /// what `run_ended`'s `ended` said.
    Over(Vec<(J, T)>),
    /// End: the queue has (`Jobs::close`).
    Closed,
}

impl<J: Clone> Runner<J> {
    /// Waits for something to do. `take` and `passed` as in `Jobs::run_when`,
    /// `ended` as in `Jobs::run_ended`.
    fn next<G, T>(
        &mut self,
        take: &impl Fn(&J) -> Option<G>,
        passed: &impl Fn(),
        ended: &impl Fn(&J) -> T,
    ) -> Next<J, G, T> {
        let on = self.on.clone();
        let mut sched = on.lock();
        let mut told = false;
        loop {
            let over = self.settle(&mut sched, ended);
            if !over.is_empty() {
                drop(sched);
                on.changed.notify_all();
                return Next::Over(over);
            }
            if !sched.is_open(self.lane) {
                return Next::Closed;
            }
            let mut given = None;
            let looked = {
                let line = locked(&self.line);
                sched.start(self.lane, |id| {
                    let held = line.iter().find(|held| held.id == id);
                    given = held.and_then(|held| take(&held.job).map(|given| (held.job.clone(), given)));
                    given.is_some()
                })
            };
            if looked.changed {
                on.changed.notify_all();
            }
            if let Some(Begun { run, stop, .. }) = looked.begun
                && let Some((job, given)) = given
            {
                self.running = Some(run);
                drop(sched);
                on.tell(&looked.joined);
                return Next::Begun { job, given, stop };
            }
            if !looked.joined.is_empty() {
                drop(sched);
                on.tell(&looked.joined);
                sched = on.lock();
                continue;
            }
            if !told && !sched.waiting(self.lane).is_empty() {
                told = true;
                drop(sched);
                passed();
                sched = on.lock();
                continue;
            }
            sched = on.changed.wait(sched).unwrap_or_else(PoisonError::into_inner);
            told = false;
        }
    }

    /// The step running is over: the queue's jobs that are with it.
    fn finish<T>(&mut self, ended: &impl Fn(&J) -> T) -> Vec<(J, T)> {
        let over = {
            let mut sched = self.on.lock();
            if let Some(run) = self.running.take() {
                sched.ended(run);
            }
            self.settle(&mut sched, ended)
        };
        // For `stop_and_wait`, the queues waiting for what it used, and those
        // whose jobs it was for too.
        self.on.changed.notify_all();
        over
    }

    /// Takes the queue's jobs that are over out of it, asking `ended` of each.
    fn settle<T>(&self, sched: &mut Sched, ended: &impl Fn(&J) -> T) -> Vec<(J, T)> {
        let mut over = Vec::new();
        for id in sched.over(self.lane) {
            sched.done(id);
            let mut line = locked(&self.line);
            let Some(at) = line.iter().position(|held| held.id == id) else { continue };
            let job = line.remove(at).job;
            drop(line);
            let said = ended(&job);
            over.push((job, said));
        }
        over
    }
}

impl<J> Drop for Runner<J> {
    /// Its thread ends, or a job's bug has it panic: the step it was running
    /// is over, for the other jobs it was for and those that wait for what it
    /// used, and with no thread its queue keeps nothing from the others.
    fn drop(&mut self) {
        let mut sched = self.on.lock();
        if let Some(run) = self.running.take() {
            sched.ended(run);
        }
        sched.open(self.lane, false);
        drop(sched);
        self.on.changed.notify_all();
    }
}

/// The jobs `ids` of `line`, in that order.
fn in_line<'a, J>(line: &'a [Held<J>], ids: &'a [JobId]) -> impl Iterator<Item = &'a Held<J>> {
    ids.iter().filter_map(|id| line.iter().find(|held| held.id == *id))
}

/// The first of the jobs `ids` of `line` that `which` finds.
fn find<'a, J>(line: &'a [Held<J>], ids: &[JobId], which: impl Fn(&J) -> bool) -> Option<&'a Held<J>> {
    ids.iter().filter_map(|id| line.iter().find(|held| held.id == *id)).find(|held| which(&held.job))
}

/// Whether one of `line`'s jobs that `same` finds waits, or runs and goes on
/// (isn't stopped).
fn is_wanted<J>(sched: &Sched, line: &[Held<J>], same: impl Fn(&J) -> bool) -> bool {
    line.iter().any(|held| sched.goes_on(held.id) && same(&held.job))
}

#[cfg(test)]
mod tests;
