// Undo and redo, from the keys (App.svelte) and from a toast's Undo after a
// removal (bulk.ts, EditView.svelte): one way, so each says what it did,
// offers the way back (Redo after an undo, Undo after a redo), says when
// there's nothing to undo or why it's refused (a later change made elsewhere
// would go with it), and does nothing on the website's demo.

import { api, docKey, type Doc } from "./api";
import { clips } from "./clips.svelte";
import { cuts } from "./cuts.svelte";
import { DEMO } from "./demo";
import { edits } from "./edits.svelte";
import { toast, type Shown } from "./toasts.svelte";
import { changing, inLine, onChange } from "./writes";

/** Undoes (or redoes) the newest change in `doc`'s history, and says what it
 *  was; in line with the changes still being saved (writes.ts), so it's never
 *  one from before them. What's pressed next that goes by what the document
 *  holds (Delete at the playhead) waits till it's shown as it is now. */
export function undoRedo(redo: boolean, doc: Doc | null) {
  if (!doc || DEMO) return;
  inLine(async () => {
    const done = await (redo ? api.redo(doc) : api.undo(doc));
    if (done) await readAgain({ ...done.doc, revision: done.revision });
    return done;
  }).then(
    (done) =>
      toast.show(
        done ? `${redo ? "Redone" : "Undone"}: ${done.label}` : redo ? "Nothing to redo" : "Nothing to undo",
        // The toast's button: on what was undone, whatever's open by then.
        done ? offer(redo ? "Undo" : "Redo", () => undoRedo(!redo, doc)) : undefined,
      ),
    (e) => toast.show(`Couldn't ${redo ? "redo" : "undo"}: ${e}`),
  );
}

/** The document put back last and the revision it was left at, and its reading (`readAgain`). */
let reading: { of: string; done: Promise<unknown> } | null = null;

/** What shows `doc`, which an undo or redo left at `revision`, loads it again;
 *  resolves once it's shown. Once for the undo's answer and for the app's news
 *  of it ("restored", App.svelte), whichever comes first. */
export function readAgain(doc: Doc & { revision: number }): Promise<unknown> {
  const of = `${docKey(doc)} ${doc.revision}`;
  if (reading?.of !== of) {
    const edit = doc.kind === "edit" ? edits.reload(doc.id) : null;
    reading = { of, done: Promise.all([edit, cuts.reload(doc), clips.reload(doc)]) };
  }
  return reading.done;
}

/** A message's Undo of the change to `doc` it tells of, while that's the
 *  newest: none if another was asked for already, and gone once one is
 *  (`toast.changed`), as undo would take that one back instead. */
export const undoOf = (doc: Doc) => offer("Undo", () => undoRedo(false, doc));

const offer = (label: string, run: () => void): Shown["action"] =>
  changing() ? undefined : { label, run, newest: true };
onChange(() => toast.changed());
