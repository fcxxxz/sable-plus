import { randomUUID } from 'node:crypto';
import { rmSync } from 'node:fs';
import { mkdir, rm, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { imageMime } from '../../src/lib/media-signatures';

const extensions = new Map([
  ['image/png', 'png'],
  ['image/jpeg', 'jpg'],
  ['image/gif', 'gif'],
  ['image/webp', 'webp'],
  ['image/avif', 'avif'],
  ['image/heic', 'heic'],
]);
const MAX_IMAGE_BYTES = 100 * 1024 * 1024;

// The renderer supplies only bytes. Never use names, paths, URLs or extensions
// from a message as shell input. SVG and non-image payloads are not opened.
export class SystemImages {
  readonly #directory: string;
  constructor(
    root: string,
    private readonly launch: (path: string) => Promise<string>
  ) {
    this.#directory = join(root, 'temporary-viewed-images');
  }
  clear(): void {
    try {
      rmSync(this.#directory, { force: true, recursive: true });
    } catch {
      /* Locked by a viewer on Windows. Retry next launch. */
    }
  }
  async open(bytes: unknown): Promise<void> {
    if (!(bytes instanceof Uint8Array) || !bytes.byteLength || bytes.byteLength > MAX_IMAGE_BYTES)
      throw new Error('Invalid image data');
    const extension = extensions.get(imageMime(bytes) ?? '');
    if (!extension) throw new Error('Unsupported image type');
    await mkdir(this.#directory, { recursive: true, mode: 0o700 });
    const path = join(this.#directory, randomUUID() + '.' + extension);
    const remove = () => rm(path, { force: true }).catch(() => {});
    try {
      await writeFile(path, bytes, { flag: 'wx', mode: 0o600 });
      const error = await this.launch(path);
      if (error) throw new Error('Image viewer unavailable');
      setTimeout(() => void remove(), 15 * 60_000).unref();
    } catch (error) {
      await remove();
      throw error;
    }
  }
}
