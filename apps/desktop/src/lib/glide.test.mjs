// The transcript's view as the page moves it (glide.ts), on a scroller that
// scrolls as a web view's does: a smooth scroll goes on frame by frame, and
// any write of the place ends it. node --test apps/desktop/src/lib/glide.test.mjs
import assert from "node:assert/strict";
import { beforeEach, mock, test } from "node:test";
import { GLIDE_MS, glides } from "./glide.ts";

/** A scroller at 1000, and `frame`, which moves its smooth scroll on by up to 100 px. */
function web() {
  let at = 1000;
  /** @type {number | null} */
  let to = null;
  return {
    get scrollTop() {
      return at;
    },
    set scrollTop(top) {
      at = top;
      to = null;
    },
    /** @param {ScrollToOptions} where */
    scrollTo({ top = 0, behavior }) {
      assert.equal(behavior, "smooth");
      to = top;
    },
    frame() {
      if (to === null) return;
      at += Math.max(-100, Math.min(100, to - at));
      if (at === to) to = null;
    },
  };
}
let page = web();
let overs = 0;
/** @type {ReturnType<typeof glides>} */
let glide;
beforeEach(() => {
  mock.timers.reset();
  mock.timers.enable({ apis: ["setTimeout"] });
  page = web();
  overs = 0;
  glide = glides(
    () => page,
    () => overs++,
  );
});

test("a glide says where it's going until it's there", () => {
  assert.equal(glide.to(), null);
  glide.start(1250);
  assert.equal(glide.to(), 1250, "before its first frame");
  page.frame();
  assert.equal(page.scrollTop, 1100);
  assert.equal(glide.to(), 1250);
  page.frame();
  page.frame();
  assert.equal(page.scrollTop, 1250);
  assert.equal(glide.to(), null);
});

test("a glide up says where it's going too", () => {
  glide.start(850);
  page.frame();
  assert.equal(glide.to(), 850);
  page.frame();
  assert.equal(glide.to(), null);
});

test("put somewhere at once, the view isn't gliding, wherever that is", () => {
  glide.start(1500);
  page.frame();
  // Between where it was and where it was going, as after rows above it are measured.
  glide.put(1200);
  assert.equal(glide.to(), null);
  page.frame();
  assert.equal(page.scrollTop, 1200);
});

test("scrolled elsewhere on its way, the view isn't gliding", () => {
  glide.start(1500);
  page.scrollTop = 700;
  assert.equal(glide.to(), null);
});

test("ended on its way by a write of another's, a glide is over once its time is up", () => {
  glide.start(1500);
  page.frame();
  page.scrollTop = 1100;
  page.frame();
  assert.equal(page.scrollTop, 1100, "it stays where it was ended");
  mock.timers.tick(GLIDE_MS - 1);
  assert.equal(overs, 0);
  mock.timers.tick(1);
  assert.equal(glide.to(), null);
  assert.equal(overs, 1, "and it's said, for the line playing to be looked for again");
});

test("a glide begun during another has its own time", () => {
  glide.start(1500);
  mock.timers.tick(GLIDE_MS - 100);
  glide.start(1600);
  mock.timers.tick(200);
  assert.equal(overs, 0);
  assert.equal(glide.to(), 1600);
  glide.end();
  mock.timers.tick(GLIDE_MS);
  assert.equal(overs, 0, "nor is anything said of one ended by the page");
});

test("with no transcript on the page yet, nothing moves", () => {
  const none = glides(
    () => null,
    () => assert.fail("nothing to be over"),
  );
  none.start(10);
  none.put(10);
  assert.equal(none.to(), null);
  mock.timers.tick(GLIDE_MS);
});
