// Stands in for @tauri-apps/plugin-updater: the demo is always current.
type Progress =
  { event: "Started"; data: { contentLength?: number } } | { event: "Progress"; data: { chunkLength: number } };
export type Update = {
  version: string;
  download(onEvent: (event: Progress) => void, options?: { timeout?: number }): Promise<void>;
  install(): Promise<void>;
  close(): Promise<void>;
};
export async function check(_options?: { timeout?: number }): Promise<Update | null> {
  return null;
}
