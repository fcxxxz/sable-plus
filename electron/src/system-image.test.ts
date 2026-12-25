import { mkdtemp, readFile, readdir, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, extname, join } from 'node:path';
import { expect, test, vi } from 'vitest';
import { SystemImages } from './system-image';

test('opens only validated raster bytes with their own filename and removes temporary copies', async () => {
  const root = await mkdtemp(join(tmpdir(), 'sable-plus-image-test-'));
  const launch = vi.fn(async (_path: string) => '');
  const viewer = new SystemImages(root, launch);
  const png = new Uint8Array(
    Buffer.from(
      'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jRZkAAAAASUVORK5CYII=',
      'base64'
    )
  );
  try {
    for (const invalid of [
      'file:///tmp/any',
      new Uint8Array([77, 90]),
      new TextEncoder().encode('<svg onload="alert(1)"/>'),
      { name: 'evil.app', bytes: png },
    ]) {
      await expect(viewer.open(invalid)).rejects.toThrow();
    }
    expect(launch).not.toHaveBeenCalled();
    await viewer.open(png);
    const [file] = launch.mock.calls[0];
    expect(extname(file)).toBe('.png');
    expect(dirname(dirname(file))).toBe(root);
    expect(await readFile(file)).toEqual(Buffer.from(png));
    launch.mockResolvedValueOnce('unsupported');
    await expect(viewer.open(png)).rejects.toThrow();
    expect(await readdir(dirname(file))).toHaveLength(1);
    viewer.clear();
    expect(await readdir(root)).toHaveLength(0);
  } finally {
    viewer.clear();
    await rm(root, { recursive: true, force: true });
  }
});
