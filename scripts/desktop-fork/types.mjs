// Use the signatures from the exact Rust source paired with the desktop binary.
import { readFileSync, writeFileSync } from 'node:fs';
const source = readFileSync('crates/sable-model-wasm/src/lib.rs', 'utf8');
const output = 'src/generated/wasm/';
const abi = await import('../../' + output + 'sable_model.js');
const types = new Map(
  Object.entries({
    String: 'string',
    '&str': 'string',
    'Vec<String>': 'string[]',
    '&[u8]': 'Uint8Array',
    bool: 'boolean',
    u32: 'number',
    usize: 'number',
    f64: 'number',
  })
);
function jsType(rust, parameter) {
  const result = rust.match(/^Result<(.+), JsError>$/);
  if (result) return jsType(result[1], parameter);
  const option = rust.match(/^Option<(.+)>$/);
  if (option)
    return jsType(option[1], parameter) + (parameter ? ' | null | undefined' : ' | undefined');
  if (!types.has(rust)) throw Error('Unknown WASM type ' + rust);
  return types.get(rust);
}
const signatures = [
  'export default function init(input: { module_or_path: Response | BufferSource | Promise<Response> }): Promise<WebAssembly.Exports>;',
  'export function initSync(input: { module: BufferSource | WebAssembly.Module }): WebAssembly.Exports;',
];
for (const [, name, args, ret] of source.matchAll(
  /#\[wasm_bindgen\(js_name = (\w+)\)\][^{}]*?pub fn \w+\(([^)]*)\)\s*->\s*([^{]+)\{/g
)) {
  if (!Object.hasOwn(abi, name)) throw Error('Missing export ' + name);
  const params = args
    .split(',')
    .map((a) => a.trim())
    .filter(Boolean)
    .map((a) => {
      const [id, type] = a.split(': ');
      return id + ': ' + jsType(type, true);
    });
  if (abi[name].length !== params.length) throw Error('Wrong arity ' + name);
  signatures.push(
    'export function ' + name + '(' + params.join(', ') + '): ' + jsType(ret.trim(), false) + ';'
  );
}
if (signatures.length !== Object.keys(abi).length) throw Error('Incomplete Rust/JS bindings');
writeFileSync(output + 'sable_model.d.ts', signatures.join('\n') + '\n');
// This import is removed by the desktop transport build.
writeFileSync(
  output + 'sable_wasm_version.d.ts',
  'declare const version: string;\nexport default version;\n'
);
