<script lang="ts">
  // A progress bar. `value` is 0..1; `paused` greys the fill; `thin` is for
  // dense lists such as the library; `indeterminate` slides while the total is unknown,
  // or with reduced motion set on the system, slowly fades in and out.
  let {
    value,
    paused = false,
    thin = false,
    indeterminate = false,
  }: { value: number; paused?: boolean; thin?: boolean; indeterminate?: boolean } = $props();
</script>

<span
  class="bar"
  class:thin
  role="progressbar"
  aria-valuemin={0}
  aria-valuemax={100}
  aria-valuenow={indeterminate ? undefined : Math.round(value * 100)}
>
  <span
    class="fill"
    class:paused
    class:indeterminate
    style:width={indeterminate ? null : `${Math.min(1, Math.max(0, value)) * 100}%`}
  ></span>
</span>

<style>
  .bar {
    display: block;
    width: 100%;
    height: 4px;
    border-radius: 2px;
    background: var(--surface-3);
    overflow: hidden;
  }

  .bar.thin {
    height: 3px;
  }

  .fill {
    display: block;
    height: 100%;
    background: var(--accent);
    transition: width 0.25s;
  }

  .fill.indeterminate {
    width: 30%;
    animation: slide 1.2s ease-in-out infinite;
  }

  @keyframes slide {
    from {
      transform: translateX(-100%);
    }
    to {
      transform: translateX(340%);
    }
  }

  /* With reduced motion: never as solid as a full bar, which is one that's done, nor gone. */
  @keyframes fade {
    from {
      opacity: 0.6;
    }
    to {
      opacity: 0.2;
    }
  }

  .fill.paused {
    background: var(--muted);
  }

  @media (prefers-reduced-motion: reduce) {
    .fill {
      transition: none;
    }

    /* How far isn't known: the whole bar, fading slowly, rather than a part of it going across. */
    .fill.indeterminate {
      width: 100%;
      animation: fade 1.5s ease-in-out infinite alternate;
    }
  }
</style>
