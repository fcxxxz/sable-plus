import { paint } from './offline-grammar.js';

self.onmessage = ({
  data: { id, code, language },
}: MessageEvent<{ id: number; code: string; language: string }>) => {
  try {
    self.postMessage({ id, html: paint(code, language) });
  } catch {
    self.postMessage({ id, html: null });
  }
};
