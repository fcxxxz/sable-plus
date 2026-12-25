import { execFileSync } from 'node:child_process';
import { access, copyFile, mkdir } from 'node:fs/promises';
import { join } from 'node:path';

const fuses = {
  runAsNode: false,
  enableCookieEncryption: true,
  enableNodeOptionsEnvironmentVariable: false,
  enableNodeCliInspectArguments: false,
  enableEmbeddedAsarIntegrityValidation: true,
  onlyLoadAppFromAsar: true,
  grantFileProtocolExtraPrivileges: false,
};

export default async function afterPack(context) {
  const { electronPlatformName, appOutDir, packager } = context;
  if (electronPlatformName === 'win32' || electronPlatformName === 'linux') {
    await access(join(appOutDir, 'locales', 'en-US.pak'));
  }
  if (packager.appInfo.id === 'local.sable.plus') {
    const dir =
      electronPlatformName === 'darwin'
        ? join(appOutDir, packager.appInfo.productFilename + '.app', 'Contents', 'Resources')
        : join(appOutDir, 'resources');
    const notices = join(dir, 'licenses');
    await mkdir(notices, { recursive: true });
    for (const name of ['LICENSE', 'LICENSE.sound', 'TRADEMARKS.md', 'SABLE-PLUS.md']) {
      await copyFile(new URL('../' + name, import.meta.url), join(notices, name));
    }
    await copyFile(
      new URL('../node_modules/highlight.js/LICENSE', import.meta.url),
      join(notices, 'highlight.js.txt')
    );
  }
  await packager.addElectronFuses(context, await packager.generateFuseConfig(fuses));

  if (electronPlatformName !== 'darwin' || packager.platformSpecificBuildOptions.identity) return;
  const app = join(appOutDir, `${packager.appInfo.productFilename}.app`);
  execFileSync('codesign', ['--force', '--deep', '--sign', '-', app], { stdio: 'inherit' });
}
