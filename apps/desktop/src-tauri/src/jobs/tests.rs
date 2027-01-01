//! The specs of the job queue (`Jobs`): one job at a time, in the order
//! asked, with what's waiting and what's running open to being taken out,
//! stopped or moved, and word of each change. Its jobs are held at a gate
//! where a test needs one running: `held` starts a queue whose jobs wait at
//! the gate till it's opened.

use super::*;

use std::sync::atomic::AtomicUsize;
use std::time::Duration;

use vodscribe_core::testkit::{Gate, WAIT, eventually};

use crate::sched::{Makes, Resource};

/// A queue whose jobs each wait at `gate` before they end, noting the order
/// they end in and how many were being made at once at most.
struct Held {
    jobs: Jobs<i32>,
    gate: Gate,
    ended: Arc<Mutex<Vec<(i32, bool)>>>,
    most_at_once: Arc<AtomicUsize>,
}

fn held() -> Held {
    let (jobs, gate) = (Jobs::new(), Gate::new());
    let ended: Arc<Mutex<Vec<(i32, bool)>>> = Arc::default();
    let (active, most_at_once) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (note, at_once, waits) = (ended.clone(), most_at_once.clone(), gate.clone());
    jobs.run("jobs-test", move |n: i32, stop| {
        at_once.fetch_max(active.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
        waits.wait();
        note.lock().unwrap().push((n, stop.load(Ordering::SeqCst)));
        active.fetch_sub(1, Ordering::SeqCst);
    })
    .unwrap();
    Held { jobs, gate, ended, most_at_once }
}

impl Held {
    /// Pushes job `n` and waits till it's the one running, at the gate.
    fn running(&self, n: i32) {
        self.jobs.push(n);
        self.gate.reached();
        assert_eq!(self.jobs.snapshot().0, Some(n));
    }

    /// Lets the jobs go and waits till `n` have ended: what they ended as.
    fn done(&self, n: usize) -> Vec<(i32, bool)> {
        self.gate.open();
        eventually("the jobs ended", || self.ended.lock().unwrap().len() >= n);
        self.ended.lock().unwrap().clone()
    }
}

/// Jobs run one at a time, in the order they were added (module doc: "Work
/// done one job at a time, in the order asked").
#[test]
fn jobs_run_one_at_a_time_in_the_order_asked() {
    let queue = held();
    queue.running(1);
    for n in [2, 3] {
        queue.jobs.push(n);
    }
    assert_eq!(queue.jobs.snapshot(), (Some(1), vec![2, 3]), "the first is made, the others wait");
    let ended: Vec<i32> = queue.done(3).into_iter().map(|(n, _)| n).collect();
    assert_eq!(ended, [1, 2, 3]);
    assert_eq!(queue.most_at_once.load(Ordering::SeqCst), 1);
}

/// Queues on one scheduler each have a place of their own: a job of one
/// runs beside another's, and neither's list has the other's (module doc:
/// "a job is one step there, which needs its queue's one place").
#[test]
fn a_queues_jobs_wait_for_no_other_queues() {
    let scheduler = Scheduler::new(Limits::of(4, false));
    let queues = [0, 1].map(|_| (Jobs::on(&scheduler, Some(1), |_| Step::default()), Gate::new()));
    for (n, (jobs, gate)) in queues.iter().enumerate() {
        let waits = gate.clone();
        jobs.run("shared-test", move |_: usize, _| waits.wait()).unwrap();
        jobs.push(n);
        jobs.push(n + 10);
        gate.reached();
    }
    for (n, (jobs, _)) in queues.iter().enumerate() {
        assert_eq!(jobs.snapshot(), (Some(n), vec![n + 10]), "both queues are at their first job");
    }
    for (jobs, gate) in &queues {
        gate.open();
        eventually("its jobs ended", || jobs.listed().is_empty());
    }
}

/// A scheduler queues share, on a computer with room for much.
fn shared() -> Arc<Scheduler> {
    Scheduler::new(Limits::of(16, false))
}

/// A queue on `scheduler` whose jobs all need one video.
fn needing_the_video(scheduler: &Arc<Scheduler>) -> Jobs<i32> {
    Jobs::on(scheduler, None, |_| Step::needing(&[Resource::Net]).making(Makes::Video(7)))
}

/// A job that needs what another queue's step makes doesn't run beside it:
/// it shows as running, its queue tells so, and it's over when that step is,
/// its end heard once (`Jobs::on`: "it's over when that step is").
#[test]
fn a_job_another_queues_step_is_for_too_is_over_with_it() {
    let scheduler = shared();
    let [first, second] = [0, 1].map(|_| needing_the_video(&scheduler));
    let (gate, told) = (Gate::new(), Arc::new(AtomicUsize::new(0)));
    let (waits, count) = (gate.clone(), told.clone());
    second.watch(move || {
        count.fetch_add(1, Ordering::SeqCst);
    });
    let (settled, was_settled) = std::sync::mpsc::channel();
    first.run("first-test", move |_, _| waits.wait()).unwrap();
    second.run_ended("second-test", |_, _| panic!("made again"), |&n| n, move |n, _| settled.send(n).unwrap()).unwrap();
    first.push(1);
    gate.reached();
    second.push(2);
    eventually("it's with the first's step", || second.snapshot() == (Some(2), vec![]));
    eventually("told it was added and begun", || told.load(Ordering::SeqCst) == 2);
    gate.open();
    assert_eq!(was_settled.recv_timeout(Duration::from_secs(5)), Ok(2));
    eventually("both are over", || first.listed().is_empty() && second.listed().is_empty());
    eventually("told it ended", || told.load(Ordering::SeqCst) == 3);
    assert!(was_settled.try_recv().is_err(), "its end was heard twice");
}

/// Stopping the job a step began for leaves the step going for another
/// queue's; stopping that one too stops it (`Stopped::Shared`).
#[test]
fn a_step_goes_on_for_another_queues_job_when_its_own_is_stopped() {
    let scheduler = shared();
    let [first, second] = [0, 1].map(|_| needing_the_video(&scheduler));
    let gates = [Gate::new(), Gate::new()];
    let stops: Arc<Mutex<Vec<bool>>> = Arc::default();
    let (waits, note) = (gates.clone(), stops.clone());
    first
        .run("first-test", move |_, stop| {
            for gate in &waits {
                gate.wait();
                note.lock().unwrap().push(stop.load(Ordering::SeqCst));
            }
        })
        .unwrap();
    second.run("second-test", |_, _| panic!("made again")).unwrap();
    first.push(1);
    gates[0].reached();
    second.push(2);
    eventually("it's with the first's step", || !second.is_waiting(|_| true));
    assert!(first.stop_running(|_| true) && !first.is_wanted(|_| true), "stopped");
    assert!(second.is_wanted(|_| true), "stopped with the other's job");
    gates[0].open();
    gates[1].reached();
    assert!(second.stop_running(|_| true) && !second.is_wanted(|_| true));
    gates[1].open();
    eventually("both are over", || first.listed().is_empty() && second.listed().is_empty());
    assert_eq!(*stops.lock().unwrap(), [false, true]);
}

/// A job's bug that ends one queue's thread stops no other queue: what its
/// step used is free, what waits in it keeps nothing, and the lock it may
/// have held is still good (`Runner`'s drop, `locked`). In the work, and in
/// what's asked under the lock.
#[test]
fn a_queue_whose_thread_panics_stops_no_other() {
    for under_the_lock in [false, true] {
        let scheduler = shared();
        let [broken, other] = [0, 1].map(|_| Jobs::on(&scheduler, None, |_| Step::needing(&[Resource::Encode])));
        for n in [1, 2] {
            broken.push(n);
        }
        let take = move |_: &i32| {
            assert!(!under_the_lock, "a bug under the lock");
            Some(())
        };
        broken.run_when("broken-test", take, || {}, |_, (), _| panic!("a bug in the work")).unwrap();
        let (made, was_made) = std::sync::mpsc::channel();
        other.run("other-test", move |n: i32, _| made.send(n).unwrap()).unwrap();
        other.push(3);
        assert_eq!(was_made.recv_timeout(Duration::from_secs(5)), Ok(3), "under the lock: {under_the_lock}");
    }
}

/// A job that can't begin yet is left waiting in its place and the next
/// taken, and it begins once the queue is woken and it can (`run_when`: "one
/// it gives nothing is passed over, left waiting in its place"; `wake`).
#[test]
fn a_job_that_cannot_begin_is_passed_over_till_the_queue_is_woken() {
    let jobs = Jobs::new();
    let (barred, passed) = (Arc::new(AtomicBool::new(true)), Arc::new(AtomicUsize::new(0)));
    let ended: Arc<Mutex<Vec<i32>>> = Arc::default();
    let (is_barred, count, note) = (barred.clone(), passed.clone(), ended.clone());
    for n in [1, 2] {
        jobs.push(n);
    }
    jobs.run_when(
        "passed-test",
        move |&n: &i32| (n != 1 || !is_barred.load(Ordering::SeqCst)).then_some(n * 100),
        move || {
            count.fetch_add(1, Ordering::SeqCst);
        },
        move |n, given, _| {
            assert_eq!(given, n * 100, "given another job's");
            note.lock().unwrap().push(n);
        },
    )
    .unwrap();
    eventually("told none can begin", || passed.load(Ordering::SeqCst) >= 1);
    assert_eq!((jobs.listed(), &ended.lock().unwrap()[..]), (vec![1], &[2][..]));
    barred.store(false, Ordering::SeqCst);
    jobs.wake();
    eventually("both made", || *ended.lock().unwrap() == [2, 1]);
}

/// A job waiting can be taken out before its turn (module doc: "a job can be
/// taken out before its turn"; `take_waiting`: "Takes the jobs `which` finds
/// out of those waiting, and returns them").
#[test]
fn a_job_waiting_can_be_taken_out_before_its_turn() {
    let queue = held();
    queue.running(1);
    for n in [2, 3, 4] {
        queue.jobs.push(n);
    }
    assert_eq!(queue.jobs.take_waiting(|&j| j == 3), [3]);
    assert_eq!(queue.jobs.take_waiting(|&j| j == 1), Vec::<i32>::new(), "the one running isn't waiting");
    let ended: Vec<i32> = queue.done(3).into_iter().map(|(n, _)| n).collect();
    assert_eq!(ended, [1, 2, 4], "3 never ran");
}

/// The job running can be stopped during its turn, and only when it's one
/// the caller names (module doc: "stopped during it"; `stop_running`: "Stops
/// the job running if it's one `which` finds; whether it was").
#[test]
fn the_job_running_can_be_stopped_during_its_turn() {
    let queue = held();
    queue.running(1);
    queue.jobs.push(2);
    assert!(!queue.jobs.stop_running(|&j| j == 2), "2 isn't running");
    assert!(queue.jobs.stop_running(|&j| j == 1));
    assert_eq!(queue.done(2), [(1, true), (2, false)], "only the one stopped is told to stop");
}

/// A job asked for while it waits waits once (`push_once`: "Adds `job` last
/// unless one `same` finds is waiting already; whether it did").
#[test]
fn a_job_asked_for_again_while_it_waits_waits_once() {
    let queue = held();
    queue.running(1);
    assert!(queue.jobs.push_once(2, |&j| j == 2));
    assert!(!queue.jobs.push_once(2, |&j| j == 2), "asked again while it waits: once is enough");
    assert_eq!(queue.jobs.snapshot(), (Some(1), vec![2]));
    queue.done(2);
}

/// A job asked for again while it runs waits to run again after it
/// (`push_once`: "Adds `job` last unless one `same` finds is waiting
/// already"; as renders are asked for: once while waiting, again once
/// running).
#[test]
fn a_job_asked_for_while_it_runs_is_queued_to_run_again_after() {
    let queue = held();
    queue.running(1);
    assert!(queue.jobs.push_once(1, |&j| j == 1));
    assert_eq!(queue.jobs.snapshot(), (Some(1), vec![1]));
    assert_eq!(queue.done(2), [(1, false), (1, false)]);
}

/// A job isn't added by `push_new` while one the same is waiting, or is
/// running and not stopped (`push_new`: "Adds `job` last unless one `same`
/// finds is waiting or running (and not stopped); whether it did").
#[test]
fn a_new_job_is_not_added_while_one_the_same_waits_or_runs() {
    let queue = held();
    queue.running(1);
    assert!(!queue.jobs.push_new(1, |&j| j == 1), "running: it's the same job");
    assert!(queue.jobs.push_new(2, |&j| j == 2));
    assert!(!queue.jobs.push_new(2, |&j| j == 2), "waiting: it's the same job");
    assert_eq!(queue.jobs.snapshot(), (Some(1), vec![2]));
    queue.done(2);
}

/// A clip deleted while its cut winds down, and another made at once that
/// SQLite gives the same id: the new one is queued, not taken for the one
/// ending (it waited, never made: drag-promise on macOS, 2026-11-01;
/// `push_front`: "one being stopped is ending, and a job asked for now is a
/// new one").
#[test]
fn a_job_asked_for_while_one_of_its_id_is_being_stopped_is_queued() {
    let queue = held();
    queue.running(7);
    assert!(!queue.jobs.push_front(7, |&j| j == 7), "running and going on: the same job");
    assert!(!queue.jobs.push_new(7, |&j| j == 7), "running and going on: the same job");
    assert!(queue.jobs.stop_running(|&j| j == 7));
    assert!(queue.jobs.push_front(7, |&j| j == 7), "being stopped: a new one");
    assert!(!queue.jobs.push_new(7, |&j| j == 7), "waiting now");
    assert_eq!(queue.jobs.snapshot(), (Some(7), vec![7]));
    queue.done(2);
}

/// A job pushed to the front goes next: moved there if it's waiting, added
/// there unless one is running (`push_front`: "Puts `job` first: the one
/// `same` finds waiting is moved there, or `job` is added there unless one is
/// running").
#[test]
fn a_job_pushed_to_the_front_goes_next() {
    let queue = held();
    queue.running(0);
    for n in [1, 2, 3] {
        queue.jobs.push(n);
    }
    assert!(!queue.jobs.push_front(3, |&j| j == 3), "moved, not added");
    assert!(queue.jobs.push_front(4, |&j| j == 4));
    assert_eq!(queue.jobs.listed(), [0, 4, 3, 1, 2]);
    assert!(!queue.jobs.push_front(0, |&j| j == 0), "running already");
    assert_eq!(queue.jobs.listed(), [0, 4, 3, 1, 2]);
    queue.done(5);
}

/// The jobs waiting that an order names are put in its order, in the places
/// they hold; the others keep theirs, and the one running stays (`reorder`;
/// module doc: "put in another order"; as the library's list of jobs is
/// dragged into another order).
#[test]
fn jobs_waiting_are_put_in_the_order_asked_and_others_keep_their_places() {
    let queue = held();
    queue.running(9);
    for n in [1, 2, 3, 4, 5] {
        queue.jobs.push(n);
    }
    // 4 dragged above 2; 3 and 5 came after the order was read.
    queue.jobs.reorder(&[1, 4, 2, 9], |&j| j);
    assert_eq!(queue.jobs.listed(), [9, 1, 4, 3, 2, 5], "2 and 4 swap places; 3 and 5 stay; 9 is running");
    queue.jobs.reorder(&[5, 1], |&j| j);
    assert_eq!(queue.jobs.listed(), [9, 5, 4, 3, 2, 1]);
    queue.jobs.reorder(&[7, 8], |&j| j);
    assert_eq!(queue.jobs.listed(), [9, 5, 4, 3, 2, 1], "none of them waiting: nothing moves");
    queue.done(6);
}

/// The job running, then those waiting, are listed in order (`listed`,
/// `snapshot`).
#[test]
fn the_job_running_and_those_waiting_are_listed_in_order() {
    let queue = held();
    assert_eq!((queue.jobs.snapshot(), queue.jobs.listed()), ((None, vec![]), vec![]), "nothing asked");
    queue.running(1);
    queue.jobs.push(2);
    queue.jobs.push(3);
    assert_eq!(queue.jobs.snapshot(), (Some(1), vec![2, 3]));
    assert_eq!(queue.jobs.listed(), [1, 2, 3]);
    queue.done(3);
}

/// A queue tells each job added, taken out or moved, and no change it didn't
/// make (`watch`: "Calls `changed` after each change to what's waiting or
/// running: a job added, taken out, begun, ended or moved"), for the list of
/// jobs the library shows.
#[test]
fn each_job_added_taken_out_or_moved_is_told_and_no_change_is_not() {
    let jobs = Jobs::new();
    let told = Arc::new(AtomicUsize::new(0));
    let count = told.clone();
    jobs.watch(move || {
        count.fetch_add(1, Ordering::SeqCst);
    });
    let seen = || told.load(Ordering::SeqCst);
    jobs.push(1);
    assert_eq!(seen(), 1);
    assert!(jobs.push_once(2, |&j| j == 2) && !jobs.push_once(2, |&j| j == 2));
    assert_eq!(seen(), 2, "not added again: no change");
    assert!(jobs.push_new(3, |&j| j == 3));
    assert!(!jobs.push_new(3, |&j| j == 3));
    assert_eq!(seen(), 3, "not added again: no change");
    assert!(!jobs.push_front(3, |&j| j == 3), "moved to the front");
    assert_eq!(seen(), 4);
    jobs.reorder(&[3, 1, 2], |&j| j);
    assert_eq!(seen(), 4, "in that order already");
    jobs.reorder(&[2, 1], |&j| j);
    assert_eq!(seen(), 5);
    assert!(jobs.take_waiting(|&j| j == 7).is_empty());
    assert_eq!(seen(), 5, "nothing taken");
    assert_eq!(jobs.take_waiting(|&j| j == 1), [1]);
    assert_eq!(seen(), 6);
}

/// A queue tells each job begun and each ended (`watch`: "a job added, taken
/// out, begun, ended or moved").
#[test]
fn each_job_begun_and_ended_is_told() {
    let jobs = Jobs::new();
    let told = Arc::new(AtomicUsize::new(0));
    let count = told.clone();
    jobs.watch(move || {
        count.fetch_add(1, Ordering::SeqCst);
    });
    let gate = Gate::new();
    let waits = gate.clone();
    jobs.run("watch-test", move |_: i32, _| waits.wait()).unwrap();
    jobs.push(1);
    gate.reached();
    eventually("told it was added and begun", || told.load(Ordering::SeqCst) == 2);
    gate.open();
    eventually("told it ended", || told.load(Ordering::SeqCst) == 3);
}

/// As Cancel in the list of jobs lands as a cut ends (`Cutter::cancel_job`):
/// the job has done its work but is still the one running. The mark
/// "canceled while running" is made and taken under the queue's lock, so it
/// never outlives the job, to show a later run of the same id as canceled
/// (`run_ended`, `stop_running_and_mark`).
#[test]
fn a_job_canceled_as_it_ends_leaves_no_mark() {
    let jobs = Jobs::new();
    let marks: Arc<Mutex<std::collections::HashSet<i32>>> = Arc::default();
    let opened = Gate::new();
    let (settled, was_settled) = std::sync::mpsc::channel();
    let taken = marks.clone();
    let held = opened.clone();
    jobs.run_ended(
        "cancel-test",
        move |_: i32, _| {
            // Its work done, about to return: the cancel comes here.
            held.wait();
        },
        move |&n| taken.lock().unwrap().remove(&n),
        move |n, marked| settled.send((n, marked)).unwrap(),
    )
    .unwrap();
    jobs.push(1);
    opened.reached();
    let mark = marks.clone();
    let canceled = jobs.stop_running_and_mark(
        |&j| j == 1,
        |&j| {
            mark.lock().unwrap().insert(j);
        },
    );
    assert!(canceled, "still running");
    opened.open();
    assert_eq!(was_settled.recv_timeout(WAIT), Ok((1, true)), "its end found the mark");
    assert!(marks.lock().unwrap().is_empty(), "a mark left behind: {:?}", marks.lock().unwrap());
    assert!(!jobs.stop_running_and_mark(|&j| j == 1, |_| panic!("not running")));
}

/// A job is wanted while it waits, or runs and isn't stopped: one that will
/// still write what it makes (`is_wanted`; `is_waiting`).
#[test]
fn a_job_is_wanted_while_waiting_or_running_unstopped() {
    let queue = held();
    queue.running(1);
    queue.jobs.push(2);
    assert!(queue.jobs.is_wanted(|&j| j == 2) && queue.jobs.is_waiting(|&j| j == 2));
    assert!(queue.jobs.is_wanted(|&j| j == 1) && !queue.jobs.is_waiting(|&j| j == 1), "running, not waiting");
    assert!(!queue.jobs.is_wanted(|&j| j == 3));
    queue.jobs.stop_running(|&j| j == 1);
    assert!(!queue.jobs.is_wanted(|&j| j == 1), "stopped: it deletes what it made");
    queue.done(2);
}

/// A job stopped and waited for has ended when the wait is over, and one
/// that is another isn't waited for (`stop_and_wait`; as a storyboard's job
/// lets go of a file about to be deleted).
#[test]
fn a_job_stopped_and_waited_for_has_ended() {
    let queue = held();
    queue.running(1);
    assert!(queue.jobs.stop_and_wait(|&j| j == 2, Duration::ZERO), "another one: nothing to wait for");
    std::thread::scope(|scope| {
        let waiting = scope.spawn(|| queue.jobs.stop_and_wait(|&j| j == 1, WAIT));
        eventually("stopped", || !queue.jobs.is_wanted(|&j| j == 1));
        assert!(queue.ended.lock().unwrap().is_empty(), "ended before it was let go");
        queue.gate.open();
        assert!(waiting.join().unwrap(), "returned with the job still running");
    });
    assert_eq!(*queue.ended.lock().unwrap(), [(1, true)], "returned before the job ended");
}

/// A job that asks for itself again just before it's stopped, as a
/// storyboard's does to let another go first, isn't left waiting for its
/// turn once it has been waited for (`stop_and_wait`: "None is left waiting
/// either"): its file is deleted then.
#[test]
fn a_job_that_asks_for_itself_again_as_its_stopped_doesnt_run_again() {
    let queue = held();
    queue.running(1);
    queue.jobs.push(2);
    // As a storyboard's is let go of (`Storyboards::let_go`).
    queue.jobs.take_waiting(|&j| j == 1);
    std::thread::scope(|scope| {
        let waiting = scope.spawn(|| queue.jobs.stop_and_wait(|&j| j == 1, Duration::from_secs(5)));
        eventually("stopped", || !queue.jobs.is_wanted(|&j| j == 1));
        queue.jobs.push(1);
        eventually("taken out again", || !queue.jobs.is_waiting(|&j| j == 1));
        queue.gate.open();
        assert!(waiting.join().unwrap(), "returned with the job still running");
    });
    assert!(!queue.jobs.is_wanted(|&j| j == 1), "it waits to run again");
    assert_eq!(queue.done(2), [(1, true), (2, false)]);
}

/// The wait for a job to end gives up after its time, and says the job is
/// still running (`stop_and_wait`: "waits up to `timeout` for it to end;
/// whether none is running now").
#[test]
fn the_wait_for_a_job_to_end_gives_up_and_says_it_is_still_running() {
    let queue = held();
    queue.running(1);
    assert!(!queue.jobs.stop_and_wait(|&j| j == 1, Duration::ZERO));
    assert!(!queue.jobs.is_wanted(|&j| j == 1), "it was told to stop");
    queue.done(1);
}
