// Stands in for @tauri-apps/plugin-updater: the demo is always current.
export type Update = { version: string; download(onEvent: unknown): Promise<void>; install(): Promise<void> };
export async function check(): Promise<Update | null> {
  return null;
}
