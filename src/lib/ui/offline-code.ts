const names = new Map<string, string>();
for (const aliases of [
  'bash sh zsh shell',
  'c h',
  'cpp c++ cxx hpp',
  'csharp cs c#',
  'css',
  'diff patch',
  'go golang',
  'java',
  'javascript js jsx mjs cjs',
  'json jsonc',
  'kotlin kt',
  'markdown md',
  'php',
  'python py',
  'rust rs',
  'sql',
  'swift',
  'typescript ts tsx',
  'xml html svg markup',
  'yaml yml',
]) {
  const group = aliases.split(' ');
  for (const alias of group) names.set(alias, group[0]);
}

let worker: Worker | undefined;
let sequence = 0;
let timer: ReturnType<typeof setTimeout> | undefined;
const pending = new Map<number, (html: string | null) => void>();

function closeWorker(): void {
  clearTimeout(timer);
  worker?.terminate();
  worker = undefined;
  for (const resolve of pending.values()) resolve(null);
  pending.clear();
}

function watch(): void {
  clearTimeout(timer);
  // Isolate slow grammars from typing and scrolling. Release the engine after an idle period.
  timer = setTimeout(closeWorker, pending.size ? 4000 : 30000);
}

export function offlineCode(code: string, language: string): Promise<string | null> | undefined {
  const name = names.get(language.toLowerCase());
  if (!name) return;
  if (!code || code.length > 100000) return Promise.resolve(null);
  if (typeof Worker === 'undefined')
    return import('./offline-grammar.js').then((m) => m.paint(code, name));
  return new Promise((resolve) => {
    const id = ++sequence;
    pending.set(id, resolve);
    try {
      if (!worker) {
        worker = new Worker(new URL('./offline-grammar.worker.ts', import.meta.url), {
          type: 'module',
        });
        worker.onerror = closeWorker;
        worker.onmessage = ({ data }: MessageEvent<{ id: number; html: string | null }>) => {
          pending.get(data.id)?.(data.html);
          pending.delete(data.id);
          watch();
        };
        watch();
      }
      worker.postMessage({ id, code, language: name });
    } catch {
      closeWorker();
    }
  });
}
