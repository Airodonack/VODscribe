// Less movement, where the system asks for it: what glides goes to its place
// at once. (What only the styles move says so itself, in its component's own
// `@media (prefers-reduced-motion: reduce)`; fades stay.)

/** Whether the system is set to show less movement. */
export const lessMotion = () => matchMedia("(prefers-reduced-motion: reduce)").matches;
