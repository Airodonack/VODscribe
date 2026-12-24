<script lang="ts">
  // Settings › Controls: every action of the key map (keymap.ts) with its
  // keys, each one removable, more added by pressing them, one action or all
  // put back as they were. A change is saved at once and shows wherever the
  // key is named (the legends under the players, the buttons' titles).
  import { tick } from "svelte";
  import { ask } from "./ask";
  import Icon from "./Icon.svelte";
  import { ACTIONS, SCOPES, isTab, label, type Action, type ActionId } from "./keymap";
  import { keys } from "./keys.svelte";
  import { listed, os } from "./platform";

  let filter = $state("");
  const groups = $derived.by(() => {
    const words = filter.trim().toLowerCase();
    const shown = (a: (typeof ACTIONS)[number]) =>
      !words ||
      a.label.toLowerCase().includes(words) ||
      keys.bindingsOf(a.id).some((b) => label(b, os).toLowerCase().includes(words));
    return SCOPES.map((g) => ({ ...g, actions: ACTIONS.filter((a) => a.scope === g.scope && shown(a)) })).filter(
      (g) => g.actions.length,
    );
  });
  const anyChanged = $derived(ACTIONS.some((a) => keys.changed(a.id)));

  // The action waiting for its new key, and keys an action is to have (one
  // pressed for it, or its own again) that another live with it already has:
  // asked about before they're taken. `list` is what it has once they are.
  let recording = $state<ActionId | null>(null);
  let clash = $state.raw<{ id: ActionId; taken: string[]; others: Action[]; list: () => string[] } | null>(null);

  function startRecording(id: ActionId) {
    clash = null;
    recording = id;
  }

  // Back to the row's "+" once it's done, so the next key isn't the window's.
  async function stopRecording(id: ActionId) {
    recording = null;
    await tick();
    focusAdd(id);
  }
  const focusAdd = (id: ActionId) => document.querySelector<HTMLElement>(`[data-add="${id}"]`)?.focus();

  // The same where the button pressed goes with what it did (a key's ×,
  // Reset, Replace, Cancel), which leaves the focus nowhere.
  async function goesWith(id: ActionId, done?: Promise<void>) {
    await done;
    await tick();
    if (!document.activeElement || document.activeElement === document.body) focusAdd(id);
  }

  // More keys to hold or lock, as Linux and some keyboards name them: like
  // Ctrl on its own, they wait for the key they're held with.
  const HELD = new Set(["Super", "Hyper", "Fn", "FnLock", "CapsLock", "NumLock", "ScrollLock", "Compose"]);

  // The press while a row waits: it's the new key, and nothing else of the
  // app's sees it (Space mustn't scroll nor F fill the screen; Escape mustn't
  // close Settings). Escape cancels; Tab moves on, as always; a modifier on
  // its own waits for the key it's held with.
  function record(e: KeyboardEvent, id: ActionId) {
    if (isTab(e)) return;
    e.preventDefault();
    e.stopPropagation();
    if (e.repeat) return;
    if (e.key === "Escape") return void stopRecording(id);
    const binding = keys.pressed(e);
    if (binding === null || HELD.has(e.key)) return;
    void stopRecording(id);
    const mine = keys.bindingsOf(id);
    if (mine.includes(binding)) return;
    const others = keys.conflicts(binding, id);
    const list = () => [...keys.bindingsOf(id), binding];
    if (others.length) clash = { id, taken: [binding], others, list };
    else void keys.set({ [id]: list() });
  }

  // Reset: its own keys back, but one given to another action since is that one's till Replace.
  function reset(id: ActionId) {
    const list = () => keys.defaultsOf(id);
    const taken = list().filter((b) => keys.conflicts(b, id).length);
    const others = ACTIONS.filter((a) => taken.some((b) => keys.conflicts(b, id).includes(a)));
    clash = others.length ? { id, taken, others, list } : null;
    if (!clash) void goesWith(id, keys.reset(id));
  }

  // Replace: the keys go from each other action that has them to this one.
  function replace() {
    if (!clash) return;
    const { id, taken, others, list } = clash;
    clash = null;
    const lists: Partial<Record<ActionId, string[]>> = { [id]: list() };
    for (const other of others)
      lists[other.id as ActionId] = keys.bindingsOf(other.id as ActionId).filter((b) => !taken.includes(b));
    void goesWith(id, keys.set(lists));
  }
  function cancel() {
    const id = clash?.id;
    clash = null;
    if (id) void goesWith(id);
  }

  /** "Undo", "Undo and Redo", "Undo, Redo and Search". */
  const named = (actions: Action[]) => listed(actions.map((a) => a.label));

  const remove = (id: ActionId, binding: string) =>
    goesWith(id, keys.set({ [id]: keys.bindingsOf(id).filter((b) => b !== binding) }));

  async function resetAll() {
    const ok = await ask("Put every keyboard control back as it was when VODscribe was new?", "Reset", "Keep");
    if (ok) await keys.resetAll();
  }

  const focus = (el: HTMLElement) => el.focus();
  const alt = os === "mac" ? "Option" : "Alt";
</script>

<section>
  <span class="eyebrow">Controls</span>
  <input type="search" placeholder="Filter controls" aria-label="Filter controls" bind:value={filter} />
  {#each groups as g (g.scope)}
    <div class="group" role="group" aria-label={g.heading}>
      <p class="label">{g.heading}</p>
      {#each g.actions as a (a.id)}
        <div class="control" data-action={a.id}>
          <span class="what">{a.label}</span>
          <span class="bindings">
            {#each keys.bindingsOf(a.id) as b (b)}
              <span class="chip"
                ><kbd>{label(b, os)}</kbd><button
                  class="remove"
                  aria-label="Remove {label(b, os)} from {a.label}"
                  title="Remove"
                  onclick={() => remove(a.id, b)}><Icon name="x" size={11} /></button
                ></span
              >
            {/each}
            {#if recording === a.id}
              <span
                class="recorder"
                role="button"
                tabindex="0"
                aria-label="Press a key for {a.label}, or Escape to cancel"
                use:focus
                onkeydown={(e) => record(e, a.id)}
                onblur={() => recording === a.id && (recording = null)}
                onclick={() => (recording = null)}>Press a key…</span
              >
            {:else}
              <button
                class="add"
                data-add={a.id}
                aria-label="Add a key to {a.label}"
                title="Add a key"
                onclick={() => startRecording(a.id)}><Icon name="plus" size={12} /></button
              >
            {/if}
          </span>
          <span class="reset">
            {#if keys.changed(a.id)}
              <button class="link" aria-label="Reset {a.label}" onclick={() => reset(a.id)}>Reset</button>
            {/if}
          </span>
        </div>
        {#if clash?.id === a.id}
          <div class="clash" role="alert">
            <span
              >{#each clash.taken as b (b)}<kbd>{label(b, os)}</kbd>{" "}{/each}Used by {named(clash.others)}.</span
            >
            <button onclick={replace}>Replace</button>
            <button onclick={cancel}>Cancel</button>
          </div>
        {/if}
      {/each}
    </div>
  {:else}
    <p class="muted hint">No control matches “{filter.trim()}”.</p>
  {/each}
  <button class="link" onclick={resetAll} disabled={!anyChanged}>Reset all controls…</button>
  <p class="muted hint note">
    Always the same: Esc cancels, deselects, leaves full screen and closes; Tab moves between buttons; keys typed in a
    text box are its own; {alt}+↑/↓ moves a row of the library; F2 renames a clip, and Enter opens a picked one in the
    editor; A adds what's picked to an edit; with the mouse, {alt}+drag on the timeline drags a clip out, as dragging
    the Clip button does, and the mouse's back and forward buttons go back and forward.
  </p>
</section>

<style>
  section {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 8px;
    padding: 14px 16px;
    justify-items: start;
  }

  input[type="search"] {
    width: 100%;
  }

  .group {
    display: grid;
    width: 100%;
    margin-top: 6px;
  }

  .label {
    margin: 0 0 2px;
    font-size: 13px;
    font-weight: 600;
  }

  /* One action a line: what it does, its keys, Reset when they're its own. */
  .control {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto 44px;
    align-items: center;
    gap: 8px;
    min-height: 30px;
    padding: 2px 0;
    border-bottom: 1px solid var(--border);
    font-size: 12px;
  }

  .bindings {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    align-items: center;
    gap: 4px;
  }

  .chip {
    display: inline-flex;
    align-items: center;
  }

  .chip kbd {
    border-top-right-radius: 0;
    border-bottom-right-radius: 0;
  }

  /* The ×, joined to its key cap. */
  .chip .remove {
    display: inline-grid;
    place-items: center;
    width: 18px;
    align-self: stretch;
    padding: 0;
    border: 1px solid var(--border);
    border-left: none;
    border-bottom-width: 2px;
    border-radius: 0 4px 4px 0;
    background: var(--surface);
    color: var(--muted);
  }

  .chip .remove:hover {
    color: var(--danger);
  }

  .add {
    display: inline-grid;
    place-items: center;
    width: 22px;
    height: 22px;
    padding: 0;
    color: var(--muted);
  }

  .recorder {
    padding: 1px 8px;
    border: 1px dashed var(--accent);
    border-radius: 4px;
    background: var(--accent-soft);
    color: var(--text);
    cursor: default;
  }

  .recorder:focus {
    outline: none;
  }

  .reset {
    text-align: right;
  }

  .clash {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: flex-end;
    gap: 8px;
    padding: 6px 0;
    border-bottom: 1px solid var(--border);
    font-size: 12px;
    color: var(--warn);
  }

  .clash button {
    padding: 2px 10px;
    font-size: 12px;
  }

  .hint {
    margin: 0;
    font-size: 12px;
  }

  .note {
    margin-top: 4px;
  }
</style>
