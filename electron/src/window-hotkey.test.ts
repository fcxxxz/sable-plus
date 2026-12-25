import { expect, test, vi } from 'vitest';
import { WindowHotkey } from './window-hotkey';

function setup(platform: NodeJS.Platform = 'darwin') {
  let handler: () => void = () => {
    throw Error('not registered');
  };
  const keys = {
    register: vi.fn((_accelerator: string, callback: () => void) => {
      handler = callback;
      return true;
    }),
    unregister: vi.fn(),
  };
  const window = {
    isDestroyed: () => false,
    isMinimized: () => false,
    isVisible: () => true,
    isFocused: () => true,
  };
  let current: typeof window | null = window;
  const hide = vi.fn(),
    show = vi.fn(),
    failed = vi.fn();
  const hotkey = new WindowHotkey(platform, keys, () => current, show, hide, failed);
  return {
    keys,
    hide,
    show,
    failed,
    window,
    hotkey,
    fire: () => handler(),
    lose: () => {
      current = null;
    },
  };
}

test('the macOS window shortcut registers once and releases only its own accelerator', () => {
  const t = setup();
  t.hotkey.enable(true);
  t.hotkey.enable(true);
  expect(t.keys.register).toHaveBeenCalledOnce();
  expect(t.keys.register.mock.calls[0][0]).toBe('Command+Shift+S');
  t.fire();
  expect(t.hide).toHaveBeenCalledOnce();
  expect(t.show).not.toHaveBeenCalled();
  t.hotkey.enable(false);
  t.hotkey.enable(false);
  expect(t.keys.unregister).toHaveBeenCalledExactlyOnceWith('Command+Shift+S');
});
test.each(['isMinimized', 'isVisible', 'isFocused', 'isDestroyed'] as const)(
  'reveals the window for %s change',
  (method) => {
    const t = setup();
    t.window[method] = () => method === 'isMinimized' || method === 'isDestroyed';
    t.hotkey.enable(true);
    t.fire();
    expect(t.show).toHaveBeenCalledOnce();
    expect(t.hide).not.toHaveBeenCalled();
  }
);
test('a closed window is recreated and a key held down cannot instantly toggle it again', () => {
  const t = setup();
  t.hotkey.enable(true);
  t.lose();
  t.fire();
  t.fire();
  expect(t.show).toHaveBeenCalledOnce();
});
test('a busy shortcut is reported and another app’s binding is never unregistered', () => {
  const t = setup();
  t.keys.register.mockReturnValueOnce(false);
  t.hotkey.enable(true);
  expect(t.failed).toHaveBeenCalledOnce();
  t.hotkey.enable(false);
  expect(t.keys.unregister).not.toHaveBeenCalled();
  t.hotkey.enable(true);
  expect(t.keys.register).toHaveBeenCalledTimes(2);
});
test('Windows uses the Control equivalent', () => {
  const t = setup('win32');
  t.hotkey.enable(true);
  expect(t.keys.register.mock.calls[0][0]).toBe('Control+Shift+S');
});
