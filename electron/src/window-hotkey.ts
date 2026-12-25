import type { BrowserWindow, GlobalShortcut } from 'electron';

type WindowState = Pick<BrowserWindow, 'isVisible' | 'isFocused' | 'isMinimized' | 'isDestroyed'>;

/** One binding owned by the application, independent of per-call shortcuts. */
export class WindowHotkey {
  private readonly accelerator: string;
  private registered = false;
  private lastPress = -Infinity;

  constructor(
    platform: NodeJS.Platform,
    private readonly shortcuts: Pick<GlobalShortcut, 'register' | 'unregister'>,
    private readonly getWindow: () => WindowState | null,
    private readonly show: () => void,
    private readonly hide: () => void,
    private readonly unavailable: () => void
  ) {
    this.accelerator = platform === 'darwin' ? 'Command+Shift+S' : 'Control+Shift+S';
  }

  enable(value: boolean): void {
    if (value === this.registered) return;
    if (!value) {
      this.shortcuts.unregister(this.accelerator);
      this.registered = false;
      this.lastPress = -Infinity;
      return;
    }
    try {
      this.registered = this.shortcuts.register(this.accelerator, () => {
        const now = performance.now();
        const repeated = now - this.lastPress < 250;
        this.lastPress = now;
        if (repeated) return;
        const window = this.getWindow();
        if (
          window &&
          !window.isDestroyed() &&
          !window.isMinimized() &&
          window.isVisible() &&
          window.isFocused()
        )
          this.hide();
        else this.show();
      });
    } catch {
      this.registered = false;
    }
    if (!this.registered) this.unavailable();
  }
}
