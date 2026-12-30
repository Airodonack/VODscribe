// The changes sent to the app and not answered yet. The app may take two
// commands in another order than they were sent (each runs as a task of its
// own), so an undo right after a change (a mark nudged, then Ctrl+Z at once)
// could undo the change before it, and a mark moved twice end where the first
// move put it: a change is sent once the one before it is answered
// (`inOrder`: api.ts, every command that's a step of undo, and undo itself).
// What goes by times on an edit's timeline waits for them all (`inTurn`): a
// stretch being cut moves what's after it.

/** What's asked for and not over yet: the changes, and the acts that make them. */
const inFlight = new Set<Promise<unknown>>();
/** The acts of those (`inTurn`, `inLine`): what they change isn't in line yet. */
const acting = new Set<Promise<unknown>>();

/** Has `set` hold `promise` until it settles. */
function hold(set: Set<Promise<unknown>>, promise: Promise<unknown>) {
  const settled = promise.then(
    () => {},
    () => {},
  );
  set.add(settled);
  settled.then(() => set.delete(settled));
}

/** Notes `change` as being saved until it settles; returns it. */
export function saving<T>(change: Promise<T>): Promise<T> {
  hold(inFlight, change);
  return change;
}

/** The last change asked for, over once it's answered, and how many are waited for. */
let last: Promise<unknown> = Promise.resolve();
let waiting = 0;
/** Told as a change is asked for (`onChange`). */
const told: (() => void)[] = [];

/** Sends a change (`send`) once those asked for before it are answered, at
 *  once if they are: the app makes them in the order asked for. */
export function inOrder<T>(send: () => Promise<T>): Promise<T> {
  for (const tell of told) tell();
  const change = (waiting++ ? last.then(send) : send()).finally(() => waiting--);
  last = change.catch(() => {});
  return saving(change);
}

/** Whether a change asked for isn't answered yet. */
export const changing = () => waiting > 0;

/** Tells `tell` each time a change is asked for. */
export const onChange = (tell: () => void) => void told.push(tell);

/** Runs `act` once what's in `before` is over (at once, if nothing is), itself an act till it's over. */
function after<T>(before: Set<Promise<unknown>>, act: () => Promise<T>): Promise<T> {
  const done = before.size ? Promise.all(before).then(act) : act();
  hold(acting, done);
  return saving(done);
}

/** Runs `act` once every change sent so far has been answered (at once, if
 *  all have), itself waited for as one: what's pressed quickly happens in
 *  the order pressed, each on what the one before left. `act` mustn't wait
 *  for another `inTurn`: it'd wait for it. */
export const inTurn = <T>(act: () => Promise<T>): Promise<T> => after(inFlight, act);

/** As `inTurn`, for an `act` that's a change itself (`inOrder`: an undo): it
 *  takes its place in line at once, before what's changed after it's asked
 *  for, waiting only for the acts before it, whose changes aren't in line yet. */
export const inLine = <T>(act: () => Promise<T>): Promise<T> => after(acting, act);
