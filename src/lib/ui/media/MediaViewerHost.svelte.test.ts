// @vitest-environment happy-dom

import { render, screen } from '@testing-library/svelte';
import { afterEach, expect, test, vi } from 'vitest';

vi.mock('#lib/core/context.js');

import { core } from '#lib/core/__mocks__/context.js';
import { imageItem } from '#lib/features/room/timeline/timeline-item-fixtures.js';
import MediaViewerHost from './MediaViewerHost.svelte';
import { mediaViewerState as viewer } from './media-viewer-state.svelte.js';

afterEach(() => {
  viewer.close();
  core.fetchMedia.mockReset();
});

test('ending a signed-in view clears media before the next session mounts', async () => {
  core.fetchMedia.mockResolvedValue(new Uint8Array(new ArrayBuffer()));
  viewer.open('$item', () => [imageItem()], vi.fn());
  const host = render(MediaViewerHost);
  await screen.findByRole('dialog');

  host.unmount();

  expect(viewer.eventId).toBeNull();
  expect(viewer.items).toEqual([]);
  expect(viewer.onJump).toBeUndefined();
  render(MediaViewerHost);
  expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
});

test('desktop opens original Matrix images through the OS without mounting the in-app gallery', async () => {
  const openImage = vi.fn().mockResolvedValue(undefined);
  vi.stubGlobal('sableElectron', { openImage, platform: 'darwin' });
  try {
    const bytes = new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10]);
    core.fetchMedia.mockResolvedValue(bytes);
    render(MediaViewerHost);
    viewer.open('$item', () => [imageItem()]);
    await vi.waitFor(() => expect(openImage).toHaveBeenCalledWith(bytes), { timeout: 650 });
    expect(core.fetchMedia).toHaveBeenCalledWith('mxc://example.org/photo', 0, 0);
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    expect(viewer.eventId).toBeNull();
  } finally {
    vi.unstubAllGlobals();
  }
});
