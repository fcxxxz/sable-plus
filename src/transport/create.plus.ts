export { createElectronTransport as createTransport } from './electron';

export function prewarmTransport(): void {
  // The native utility process is started by Electron before the first window.
}
