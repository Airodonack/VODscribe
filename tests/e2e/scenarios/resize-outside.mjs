// A clip resized without opening it: its pill's end edge, which shows once
// the pill is hovered, dragged a quarter of the pill to the left makes the
// two-second clip half a second shorter, and Ctrl+Z puts it back; Escape on
// the way leaves the clip as it was. The clip then put in an edit, a group
// there: its band's end edge dragged the same way does the same to the
// group, and Ctrl+Z there puts that back.

import { MINUTE, until } from "../lib/app.mjs";

export default {
  name: "resize-outside",
  async run(app, { fixtures, log }) {
    await app.toLibrary();
    const vod = await app.addAndTranscribe(fixtures.landed);
    await app.openPaused(vod.id);
    const clip = await app.clipOneToThree(vod.id);

    /** Drags the end edge of `selector` a quarter of its width to the left, as the page gets
     *  it, with Escape pressed before it's let go if `escape`. */
    const dragEnd = (selector, escape = false) =>
      app.js(
        `const el = document.querySelector(arguments[0]);
         const grip = el.querySelector('[data-grip="end"]').getBoundingClientRect();
         const [x, y, by] = [grip.left + grip.width / 2, grip.top + grip.height / 2, el.getBoundingClientRect().width / 4];
         const at = (x, buttons) => ({ bubbles: true, cancelable: true, clientX: x, clientY: y, button: 0, buttons, isPrimary: true, pointerId: 1 });
         el.querySelector('[data-grip="end"]').dispatchEvent(new PointerEvent("pointerdown", at(x, 1)));
         for (let i = 1; i <= 5; i++) window.dispatchEvent(new PointerEvent("pointermove", at(x - (by * i) / 5, 1)));
         if (arguments[1]) document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
         window.dispatchEvent(new PointerEvent("pointerup", at(x - by, 0)));`,
        selector,
        escape,
      );
    const edge = (selector) =>
      until(
        `the end edge of ${selector}`,
        () => app.js(`return !!document.querySelector(arguments[0] + ' [data-grip="end"]')`, selector),
        10_000,
      );
    /** What clip or edit `id` plays, once it ends at `end` seconds, to a frame or two. */
    const endsAt = (id, end) =>
      until(
        `it to end at ${end} s`,
        async () => {
          const { pieces } = await app.invoke("get_edit", { id });
          return pieces.length === 1 && Math.abs(pieces[0].end - end) < 0.1 && Math.abs(pieces[0].start - 1) < 0.1;
        },
        MINUTE,
      );

    const pill = `.chip[data-clip="${clip.id}"]`;
    await app.js(`document.querySelector(arguments[0]).dispatchEvent(new MouseEvent("mouseenter"))`, pill);
    await edge(pill);
    // Called off: had it been kept, the drag after it would end the clip before 2.5 s.
    await dragEnd(pill, true);
    await dragEnd(pill);
    await endsAt(clip.id, 2.5);
    if (await app.js(`return document.querySelector(arguments[0]).classList.contains("chosen")`, pill))
      throw new Error("the drag of its edge picked the pill");
    await app.key("z", { cmd: true });
    await endsAt(clip.id, 3);
    log("the pill's end dragged from 3 s to 2.5, and undone");

    const edit = await app.invoke("create_edit");
    await app.invoke("add_to_edit", { editId: edit.id, clipId: clip.id });
    const row = `.vod.edit[data-key="-${edit.id}"] button.main`;
    await until("the edit's row", () => app.js(`return !!document.querySelector(arguments[0])`, row), 10_000);
    await app.click(row);
    const { pieces } = await app.invoke("get_edit", { id: edit.id });
    const band = `[data-piece="${pieces[0].group.id}"]`;
    await edge(band);
    await dragEnd(band);
    await endsAt(edit.id, 2.5);
    await app.key("z", { cmd: true });
    await endsAt(edit.id, 3);
    log("the group's end dragged from 3 s to 2.5, and undone");
  },
};
