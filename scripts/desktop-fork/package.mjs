import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { resolve, join } from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
const root = fileURLToPath(new URL('../../', import.meta.url));
const cwd = join(root, 'electron');
const builder = createRequire(join(cwd, 'package.json')).resolve('electron-builder/cli.js');
const cache = resolve(process.argv[3] ?? join(root, '.desktop-cache'));
const platform = process.argv[2];
const pinned = JSON.parse(readFileSync(new URL('./targets.json', import.meta.url), 'utf8'));
if (!Object.hasOwn(pinned.targets, platform)) throw new Error('Unknown desktop target');
const target = pinned.targets[platform];
const { os, arch, modules } = target;
const builderTarget = { darwin: 'mac', win32: 'win', linux: 'linux' }[os];
const version = process.env.VITE_APP_VERSION || pinned.upstream;
if (!/^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/.test(version))
  throw new Error('Invalid desktop version');
const zip = join(cache, 'electron-v' + pinned.electron + '-' + os + '-' + arch + '.zip');
const native = join(cache, 'native', platform);
function verify(file, digest) {
  if (createHash('sha256').update(readFileSync(file)).digest('hex') !== digest)
    throw new Error('Unexpected release binary ' + file);
}
verify(zip, target.electronSha256);
for (const [name, digest] of Object.entries(modules)) verify(join(native, name), digest);
const env = {
  ...process.env,
  SABLE_IDENTIFIER: 'local.sable.plus',
  VITE_APP_VERSION: version,
  SABLE_PREBUILT_TARGET: os + '-' + arch,
  VITE_SENTRY_DSN: '',
  SABLE_PREBUILT_DIR: native,
  CSC_IDENTITY_AUTO_DISCOVERY: 'false',
};
const run = (...args) => execFileSync(process.execPath, args, { env, cwd, stdio: 'inherit' });
run('build.mjs', '--release');
run(
  builder,
  '--publish',
  'never',
  '--dir',
  '--' + builderTarget,
  '--' + arch,
  '-c.extraMetadata.version=' + version,
  '--config',
  'electron-builder.plus.yml',
  '-c.electronDist=' + zip
);
