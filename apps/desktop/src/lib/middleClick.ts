// The app's links open in the user's browser: each has an `onclick` for it.
// A middle click isn't a click (`auxclick`), and left alone the web view
// takes the app's window to the site. So it does what a click does.

/** The window's `auxclick` (routes/+page.svelte). */
export function middleClick(e: MouseEvent) {
  if (e.button !== 1) return;
  const link = (e.target as Element).closest<HTMLAnchorElement>("a[href]");
  if (!link) return;
  e.preventDefault();
  link.click();
}
