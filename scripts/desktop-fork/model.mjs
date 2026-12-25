// Reuse the exact 26.12.3 wasm-bindgen ABI from the matching installed desktop
// release. The default upstream scripts/build/build-wasm.mjs path stays intact.
import { readFileSync, writeFileSync, readdirSync, mkdirSync, copyFileSync } from 'node:fs';
import { join } from 'node:path';
import ts from 'typescript';
import { createHash } from 'node:crypto';
const resources = process.argv[2] || '/Applications/Sable.app/Contents/Resources';
const root = join(resources, 'dist'),
  immutable = join(root, '_app/immutable');
const out = 'src/generated/wasm';
mkdirSync(out, { recursive: true });
const wasm = readdirSync(join(immutable, 'assets')).find(
  (n) => n.startsWith('sable_model_bg.') && n.endsWith('.wasm')
);
if (!wasm || JSON.parse(readFileSync('package.json')).version !== '26.12.3')
  throw new Error('Expected Sable 26.12.3');
const path = join(immutable, 'assets', wasm);
const exports = new Set(
  WebAssembly.Module.exports(new WebAssembly.Module(readFileSync(path))).map((x) => x.name)
);
const names = new Set(
  [...readFileSync('src/lib/model/model.ts', 'utf8').matchAll(/wasm\.(\w+)\(/g)].map((m) => m[1])
);
const raw = readdirSync(join(immutable, 'chunks'))
  .filter((n) => n.endsWith('.js'))
  .map((n) => readFileSync(join(immutable, 'chunks', n), 'utf8'))
  .find((t) => t.includes('./sable_model_bg.js') && t.includes('.parseSearchQuery('));
const sw = readFileSync(join(root, 'service-worker.js'), 'utf8');
for (const [data, sha] of [
  [readFileSync(path), 'ee053a64b7613db0857ecbf1180afa9611fc2da79e0022a289cab7b775c4bb40'],
  [raw, 'cfc5e4e08ad2ca6b0422e8b4bb8e822cbfbf24a378f81d88b84618824bd82807'],
  [sw, 'fed00b1ab681ac5b486a576d20bb8382204439f833d2f3e780cb4dd314ee57e1'],
]) {
  if (createHash('sha256').update(data).digest('hex') !== sha)
    throw Error('Unexpected Sable component. Use 26.12.3.');
}
const begin = raw.indexOf('function e(e,t){');
const end = raw.indexOf('var nt=`/_app/immutable/assets/sable_model_bg.');
if (begin < 0 || end < begin || !raw.includes('async function et(e)'))
  throw new Error('Unknown model bindings. Use the upstream wasm build.');
const core = raw
  .slice(begin, end)
  .replace('/_app/immutable/assets/' + wasm, './sable_model_bg.wasm');
const file = ts.createSourceFile('model.js', core, ts.ScriptTarget.Latest, true, ts.ScriptKind.JS);
const aliases = [];
for (const n of file.statements) {
  if (!ts.isFunctionDeclaration(n)) continue;
  const name = n
    .getText(file)
    .match(/\bV\.(\w+)\(/g)
    ?.map((x) => x.slice(2, -1))
    .find((x) => names.has(x));
  if (name) {
    aliases.push(n.name.text + ' as ' + name);
    names.delete(name);
  }
}
const service = [];
for (const missing of names) {
  if (!exports.has(missing)) throw new Error('Missing ABI ' + missing);
  const pos = sw.indexOf('.' + missing + '(');
  const i = sw.lastIndexOf('function ', pos),
    j = sw.indexOf('function ', pos);
  if (pos < 0 || i < 0 || j < i) throw new Error('Missing service worker function ' + missing);
  const fn = sw
    .slice(i, j)
    .replace(/^function \w+\(/, 'export function ' + missing + '(')
    .replace(
      /\b(N|A|M|At|j|k)\b/g,
      (name) => ({ N: 'V', A: 'F', M: 'B', At: 'M', j: 'I', k: 'k' })[name]
    );
  service.push(fn);
}
copyFileSync(path, join(out, 'sable_model_bg.wasm'));
writeFileSync(
  join(out, 'sable_model.js'),
  [
    core,
    'export {et as default, ' + aliases.join(', ') + '};',
    ...service,
    'export function initSync({module}) { if (V !== undefined) return V; const m = module instanceof WebAssembly.Module ? module : new WebAssembly.Module(module); return Qe(new WebAssembly.Instance(m,Je()),m); }',
  ].join('\n')
);
const m = await import('../../' + out + '/sable_model.js');
await m.default({ module_or_path: readFileSync(path) });
if (!m.parseSearchQuery('test') || !m.visibleName('hello'))
  throw new Error('Model smoke test failed');
console.log(
  'Verified',
  aliases.length + service.length,
  'WASM functions against the upstream desktop module'
);

await import('./types.mjs');
