import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { resolve, join } from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
const root = fileURLToPath(new URL('../../', import.meta.url));
const cwd = join(root, 'electron');
const builder = createRequire(join(cwd, 'package.json')).resolve('electron-builder/cli.js');
const cache = resolve(process.argv[3] ?? join(root, '../target/alpha2'));
const platform = process.argv[2];
const pinned = {
  mac: [
    'darwin-arm64',
    'dc75a922132e76691ab5fbbbd35c57faf0f584752ceb047cdb1cd207b3711eec',
    'b5b7f83936ad373d47552e1b14c20088c83c5ad8d884c60a2e150f07bd36ba05',
    '613a2ce9e69a811a3fa04cf5ecfc3a82a6da0f8be1fd2c2cc5f75408020876f1',
  ],
  windows: [
    'win32-x64',
    'e7677a96d51a3c6f4eb6b3d9fc68600f50720e31b9d9ce2f5afab1bbe091348d',
    '657ac3f398ce086ffe5eba47fb6ce877fed63b33bb421e7c87a90d2d611fbf1b',
    '7c33f70a86bff99a852cd4bcbe07194e89bf7d5086eddcd6316ff662a81b8336',
  ],
};
if (!Object.hasOwn(pinned, platform)) throw new Error('Expected mac or windows');
const [suffix, ...digests] = pinned[platform];
const zip = join(cache, 'electron-v45.6.1-' + suffix + '.zip');
const native = join(cache, 'native', platform);
const files = [zip, join(native, 'sable_node.node'), join(native, 'sable_audiofox.node')];
for (const [i, path] of files.entries()) {
  if (createHash('sha256').update(readFileSync(path)).digest('hex') !== digests[i])
    throw new Error('Unexpected release binary ' + path);
}
const env = {
  ...process.env,
  SABLE_IDENTIFIER: 'local.sable.plus',
  VITE_APP_VERSION: '26.12.3',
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
  ...(platform === 'mac' ? ['--mac', '--arm64'] : ['--win', '--x64']),
  '--config',
  'electron-builder.plus.yml',
  '-c.electronDist=' + zip
);
