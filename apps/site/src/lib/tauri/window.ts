// Stands in for @tauri-apps/api/window: the demo is part of a page that's already showing.
export function getCurrentWindow() {
  return { show: async () => {}, setFullscreen: async (_on: boolean) => {}, scaleFactor: async () => 1 };
}
