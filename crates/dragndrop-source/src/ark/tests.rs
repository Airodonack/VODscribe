use super::*;

use std::sync::atomic::AtomicUsize;

/// A test's file: made once `ready` says, or failed.
struct Test {
    path: PathBuf,
    ready: Arc<Mutex<Option<Result<(), String>>>>,
}

impl Item for Test {
    fn name(&self) -> String {
        self.path.file_name().unwrap().to_string_lossy().into_owned()
    }
    fn state(&self) -> State {
        match &*self.ready.lock().unwrap() {
            None => State::Making(None),
            Some(Ok(())) => State::Ready(self.path.clone()),
            Some(Err(why)) => State::Failed(why.clone()),
        }
    }
}

/// A test's file that counts how often it's looked at.
struct Polled {
    of: Test,
    polls: Arc<AtomicUsize>,
}

impl Item for Polled {
    fn name(&self) -> String {
        self.of.name()
    }
    fn state(&self) -> State {
        self.polls.fetch_add(1, Ordering::SeqCst);
        self.of.state()
    }
}

/// A test's file that's ready, and goes by another name than its own.
struct Named(PathBuf, &'static str);

impl Item for Named {
    fn name(&self) -> String {
        self.1.into()
    }
    fn state(&self) -> State {
        State::Ready(self.0.clone())
    }
}

fn dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("dragndrop-source-ark-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("made")).unwrap();
    std::fs::create_dir_all(dir.join("folder")).unwrap();
    dir
}

/// Waits, ten seconds at most, until `done` says so.
fn eventually(what: &str, done: impl Fn() -> bool) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !done() {
        assert!(std::time::Instant::now() < until, "gave up waiting for {what}");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

fn ready_item(path: PathBuf) -> Box<dyn Item> {
    Box::new(Test { path, ready: Arc::new(Mutex::new(Some(Ok(())))) })
}

/// What's in `folder`, by name, in order.
fn names_in(folder: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(folder).unwrap();
    let mut names: Vec<_> = entries.map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

/// Each file goes into the folder as it's made, in order, under its own
/// name, numbered if one's there; the copies end once the last is in (module
/// doc: "each file is copied there as it's made, one by one"; `copy_all`:
/// "Copies each of `items` into `folder` once it's made ... another if one's
/// there").
#[test]
fn the_files_are_copied_into_the_folder_as_they_are_made() {
    let dir = dir("copied");
    let (a, b) = (dir.join("made/a.mp4"), dir.join("made/b.mp4"));
    std::fs::write(&a, "a").unwrap();
    std::fs::write(&b, "b").unwrap();
    std::fs::write(dir.join("folder/a.mp4"), "theirs").unwrap();
    let made_b = Arc::new(Mutex::new(None));
    let items: Vec<Box<dyn Item>> = vec![ready_item(a), Box::new(Test { path: b, ready: made_b.clone() })];
    let folder = dir.join("folder");
    let copying = std::thread::spawn(move || copy_all(&items, &folder));
    eventually("the first copied", || dir.join("folder/a (2).mp4").is_file());
    assert!(!copying.is_finished(), "over before the second was made");
    assert_eq!(std::fs::read_to_string(dir.join("folder/a (2).mp4")).unwrap(), "a", "the first, numbered");
    assert!(!dir.join("folder/b.mp4").exists(), "the second is there before it was made");
    *made_b.lock().unwrap() = Some(Ok(()));
    assert_eq!(copying.join().unwrap(), Ok(()));
    assert_eq!(std::fs::read_to_string(dir.join("folder/b.mp4")).unwrap(), "b");
    assert_eq!(std::fs::read_to_string(dir.join("folder/a.mp4")).unwrap(), "theirs", "theirs kept");
    let _ = std::fs::remove_dir_all(&dir);
}

/// One that won't be made stops the copies, and says why (`copy_all`: "stops
/// at one that can't be"; `Offer::new`'s answer to the drag).
#[test]
fn a_file_that_fails_stops_the_copies() {
    let dir = dir("failed");
    let failed = Arc::new(Mutex::new(Some(Err("blocked".to_string()))));
    let items: Vec<Box<dyn Item>> = vec![Box::new(Test { path: dir.join("made/a.mp4"), ready: failed })];
    assert_eq!(copy_all(&items, &dir.join("folder")), Err("blocked".into()));
    assert_eq!(std::fs::read_dir(dir.join("folder")).unwrap().count(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The copies go in the files' order, "one by one": the second made before
/// the first waits for it.
#[test]
fn a_file_made_before_the_one_ahead_of_it_waits_for_it() {
    let dir = dir("order");
    let (a, b) = (dir.join("made/a.mp4"), dir.join("made/b.mp4"));
    std::fs::write(&a, "a").unwrap();
    std::fs::write(&b, "b").unwrap();
    let made_a = Arc::new(Mutex::new(None));
    let polls = Arc::new(AtomicUsize::new(0));
    let items: Vec<Box<dyn Item>> =
        vec![Box::new(Polled { of: Test { path: a, ready: made_a.clone() }, polls: polls.clone() }), ready_item(b)];
    let folder = dir.join("folder");
    let copying = std::thread::spawn(move || copy_all(&items, &folder));
    // The loop has gone round, with the second ready all along.
    eventually("the loop to look at the first again", || polls.load(Ordering::SeqCst) >= 3);
    assert_eq!(std::fs::read_dir(dir.join("folder")).unwrap().count(), 0, "the second went ahead of the first");
    *made_a.lock().unwrap() = Some(Ok(()));
    assert_eq!(copying.join().unwrap(), Ok(()));
    assert_eq!(std::fs::read_to_string(dir.join("folder/a.mp4")).unwrap(), "a");
    assert_eq!(std::fs::read_to_string(dir.join("folder/b.mp4")).unwrap(), "b");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A name that's taken goes by " (2)", " (3)" and so on, before its
/// extension, and the files already there are never written over (`copy_all`:
/// "another if one's there"; parts.rs `unique_path`).
#[test]
fn a_name_taken_twice_is_numbered_on_to_the_next_free() {
    let dir = dir("numbered");
    let from = dir.join("made/clip.mp4");
    std::fs::write(&from, "new").unwrap();
    for taken in ["clip.mp4", "clip (2).mp4"] {
        std::fs::write(dir.join("folder").join(taken), "theirs").unwrap();
    }
    assert_eq!(copy_all(&[ready_item(from)], &dir.join("folder")), Ok(()));
    assert_eq!(std::fs::read_to_string(dir.join("folder/clip (3).mp4")).unwrap(), "new");
    for taken in ["clip.mp4", "clip (2).mp4"] {
        assert_eq!(std::fs::read_to_string(dir.join("folder").join(taken)).unwrap(), "theirs", "{taken}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A file that can't be put in the folder (here one made and gone) stops the
/// copies, and says why; what went before stays, and no
/// half-written copy is left (`copy_one`: written beside, renamed once whole).
#[test]
fn a_file_that_cannot_be_copied_stops_the_copies() {
    let dir = dir("unwritable");
    let a = dir.join("made/a.mp4");
    std::fs::write(&a, "a").unwrap();
    let items = vec![ready_item(a), ready_item(dir.join("made/gone.mp4"))];
    let folder = dir.join("folder");
    let failed = copy_all(&items, &folder).unwrap_err();
    assert!(!failed.is_empty(), "no reason given");
    assert_eq!(std::fs::read_to_string(folder.join("a.mp4")).unwrap(), "a", "the one before it");
    assert_eq!(names_in(&folder), ["a.mp4"], "a half-written copy left");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A file that goes by another name than its own (a video kept under a
/// number, say) lands under that one, and never outside the folder
/// (`copy_all`: "under its own name (`Item::name`...)"; `landing_name`: "one
/// with a folder in it doesn't lead out of where the copy goes").
#[test]
fn a_file_lands_under_the_name_it_goes_by() {
    let dir = dir("named");
    let from = dir.join("made/71.mp4");
    std::fs::write(&from, "a").unwrap();
    let items: Vec<Box<dyn Item>> =
        vec![Box::new(Named(from.clone(), "Day 1.mp4")), Box::new(Named(from, "../../Day 2.mp4"))];
    assert_eq!(copy_all(&items, &dir.join("folder")), Ok(()));
    assert_eq!(names_in(&dir.join("folder")), ["Day 1.mp4", "Day 2.mp4"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// One named as a MOV before it was made, which is an MP4 after all, lands
/// as the MP4 it is; one with no ending keeps the name's (`landing_name`:
/// "ending as `file` does, which may have come out in another format").
#[test]
fn a_file_lands_with_the_ending_it_was_made_with() {
    let dir = dir("ending");
    let (mp4, bare) = (dir.join("made/x.mp4"), dir.join("made/x"));
    std::fs::write(&mp4, "a").unwrap();
    std::fs::write(&bare, "b").unwrap();
    // The number of a name that's taken goes before that ending too.
    std::fs::write(dir.join("folder/Day 2.mp4"), "theirs").unwrap();
    let items: Vec<Box<dyn Item>> = vec![
        Box::new(Named(mp4.clone(), "Vol. 1.mov")),
        Box::new(Named(mp4, "Day 2.mov")),
        Box::new(Named(bare, "Day 3.mov")),
    ];
    assert_eq!(copy_all(&items, &dir.join("folder")), Ok(()));
    assert_eq!(names_in(&dir.join("folder")), ["Day 2 (2).mp4", "Day 2.mp4", "Day 3.mov", "Vol. 1.mp4"]);
    assert_eq!(std::fs::read_to_string(dir.join("folder/Day 2.mp4")).unwrap(), "theirs");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Two copies of one name into one folder at once each have a part of their
/// own, and both land whole (`Parts::begin`: "two drags may put the same file
/// in one folder at once").
#[test]
fn two_copies_at_once_into_one_folder_are_both_whole() {
    let dir = dir("at-once");
    let folder = dir.join("folder");
    let parts = Parts::new();
    let (one, two) = (parts.begin(&folder).unwrap(), parts.begin(&folder).unwrap());
    std::fs::write(&one.path, "one").unwrap();
    std::fs::write(&two.path, "tw").unwrap();
    let read = |path: PathBuf| std::fs::read_to_string(path).unwrap();
    assert_eq!(read(one.named("Day 1.mp4").unwrap()), "one", "the other's bytes");
    std::fs::write(&two.path, "two").unwrap();
    assert_eq!(read(two.named("Day 1.mp4").unwrap()), "two");
    assert_eq!(names_in(&folder), ["Day 1 (2).mp4", "Day 1.mp4"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A copy that fails partway, as on a full disk, leaves nothing in the
/// folder (module doc: "What a copy cut short has written goes"). (Linux
/// gives an error to who reads its own memory at 0: the copy is begun by
/// then.)
#[test]
fn a_copy_that_fails_partway_leaves_nothing() {
    let dir = dir("partway");
    let folder = dir.join("folder");
    let failed = copy_all(&[ready_item("/proc/self/mem".into())], &folder).unwrap_err();
    assert!(!failed.is_empty(), "no reason given");
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0, "what it had copied stays");
    let _ = std::fs::remove_dir_all(&dir);
}

/// One cut short is on the list from before it's there till it's gone
/// (`Parts::begin`: "Listed before it's there"; `Part`: "let go of before
/// it's `named`, it's taken away").
#[test]
fn a_part_is_listed_till_it_is_gone() {
    let dir = dir("listed");
    let (folder, list) = (dir.join("folder"), dir.join("list"));
    let parts = Parts::new();
    parts.keep_in(list.clone());
    let part = parts.begin(&folder).unwrap();
    std::fs::write(&part.path, "half").unwrap();
    assert!(list.is_file(), "killed here, no start would know of it");
    drop(part);
    assert_eq!(names_in(&folder), [""; 0]);
    assert!(!list.exists(), "still listed");
    assert!(copy_one(&parts, Path::new("/proc/self/mem"), "Day 1.mp4", &folder).is_err());
    assert_eq!(names_in(&folder), [""; 0]);
    assert!(!list.exists(), "still listed");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The program killed while it copies, the next start takes away what it had
/// written; one in a folder that's away then, a start once it's back; and
/// nothing else, whatever the list says (`Parts::keep_in`: "Only files with
/// a part's name"; "One in a folder that's away … stays listed").
#[test]
fn a_part_left_by_a_kill_goes_at_the_next_start() {
    let dir = dir("killed");
    let (folder, away, list) = (dir.join("folder"), dir.join("away"), dir.join("list"));
    std::fs::create_dir_all(&away).unwrap();
    let parts = Parts::new();
    parts.keep_in(list.clone());
    for folder in [&folder, &away] {
        let part = parts.begin(folder).unwrap();
        std::fs::write(&part.path, "half").unwrap();
        // Killed: nothing of its own runs.
        std::mem::forget(part);
    }
    std::fs::rename(&away, dir.join("unplugged")).unwrap();
    // A list from elsewhere may name a file of the user's, or lead to one by a link.
    let theirs = folder.join("Day 1.mp4");
    let link = folder.join(".dragndrop-1-1.part");
    std::fs::write(&theirs, "theirs").unwrap();
    std::os::unix::fs::symlink(&theirs, &link).unwrap();
    let mut listed = std::fs::read(&list).unwrap();
    for path in [&theirs, &link] {
        listed.extend_from_slice(path.to_str().unwrap().as_bytes());
        listed.push(0);
    }
    std::fs::write(&list, listed).unwrap();

    Parts::new().keep_in(list.clone());
    assert_eq!(names_in(&folder), [".dragndrop-1-1.part", "Day 1.mp4"], "not just what was cut short");
    std::fs::remove_file(&link).unwrap();
    std::fs::rename(dir.join("unplugged"), &away).unwrap();
    assert_eq!(names_in(&away).len(), 1);
    Parts::new().keep_in(list.clone());
    assert_eq!(names_in(&away), [""; 0], "the folder back, it stays");
    assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "theirs");
    assert!(!list.exists(), "still listed");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The list is a new file each time: a link where it's written (your folder
/// may have come from elsewhere) goes, and the file it leads to stays as it
/// was; so does what a kill as it was written left (`List::save`: "a new file
/// each time, never written through one").
#[test]
fn a_link_where_the_list_is_written_is_not_written_through() {
    let dir = dir("list-link");
    let (list, new, theirs) = (dir.join("list"), dir.join("list.new"), dir.join("theirs"));
    std::fs::write(&theirs, "theirs").unwrap();
    std::fs::write(&new, "half").unwrap();
    let parts = Parts::new();
    parts.keep_in(list.clone());
    assert!(!new.exists(), "a list half written stays for good");
    std::os::unix::fs::symlink(&theirs, &new).unwrap();
    let part = parts.begin(&dir.join("folder")).unwrap();
    assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "theirs", "written through the link");
    assert!(std::fs::symlink_metadata(&list).unwrap().is_file(), "the link is the list now");
    drop(part);
    assert_eq!(names_in(&dir), ["folder", "made", "theirs"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// As the program quits, what it's copying goes at once, the copy never gets
/// its name, and no other begins (`Parts::stop`).
#[test]
fn quitting_takes_away_what_is_being_copied() {
    let dir = dir("quit");
    let folder = dir.join("folder");
    let parts = Parts::new();
    let part = parts.begin(&folder).unwrap();
    std::fs::write(&part.path, "half").unwrap();
    parts.stop();
    assert_eq!(names_in(&folder), [""; 0]);
    assert!(part.named("Day 1.mp4").is_err());
    assert!(parts.begin(&folder).is_err(), "the next file of the drag begun as it quits");
    assert_eq!(names_in(&folder), [""; 0]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A drag of no files is copied at once.
#[test]
fn no_files_are_no_copies() {
    let dir = dir("none");
    assert_eq!(copy_all(&[], &dir.join("folder")), Ok(()));
    let _ = std::fs::remove_dir_all(&dir);
}
