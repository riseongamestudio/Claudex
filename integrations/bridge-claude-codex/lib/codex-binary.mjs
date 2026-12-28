// Locate the native Codex executable without a shell. `codex.cmd` shims cannot be spawned safely
// without shell:true, so resolve the vendored codex.exe from the @openai/codex package the shim runs.
// That package ships only bin/codex.js; the binary lives in an optional platform package installed under
// the alias names below (its optionalDependencies), which codex.js finds with Node's node_modules walk.
import fs from 'node:fs';
import path from 'node:path';
import os from 'node:os';

const PLATFORMS = {
  x64: ['codex-win32-x64', 'x86_64-pc-windows-msvc'],
  arm64: ['codex-win32-arm64', 'aarch64-pc-windows-msvc'],
};
const LAUNCHER = /"((?:%~?dp0%?|[A-Za-z]:)[^"\r\n]*[\\/]codex\.js)"/i;
// Volta's shim carries no path; its package image is <VOLTA_HOME>\tools\image\packages\<name>, and the source
// directory inside it depends on the package manager (npm: the root, pnpm: 5, yarn: lib).
const VOLTA_SOURCE_DIRS = ['', '5', 'lib'];

function readShim(file) {
  const descriptor = fs.openSync(file, 'r');
  try {
    const buffer = Buffer.alloc(8192);
    return buffer.toString('utf8', 0, fs.readSync(descriptor, buffer, 0, buffer.length, 0));
  } finally { fs.closeSync(descriptor); }
}

// Package roots (the directories holding bin/codex.js) that the shim at `directory\codex.cmd` can belong to.
function packageRoots(directory, read) {
  const roots = [];
  let shim = '';
  try { shim = read(path.join(directory, 'codex.cmd')); } catch { /* unreadable: fall back to the npm layout */ }
  // npm (cmd-shim) writes %dp0%\node_modules\..., pnpm (@zkochan/cmd-shim) %~dp0\... or an absolute path.
  const launcher = LAUNCHER.exec(shim)?.[1];
  if (launcher) roots.push(path.dirname(path.dirname(path.normalize(launcher.replace(/^%~?dp0%?/i, () => directory)))));
  if (/\bvolta run\b/i.test(shim) && path.basename(directory).toLowerCase() === 'bin') {
    const image = path.join(path.dirname(directory), 'tools', 'image', 'packages', '@openai', 'codex');
    for (const source of VOLTA_SOURCE_DIRS) roots.push(path.join(image, source, 'node_modules', '@openai', 'codex'));
  }
  roots.push(path.join(directory, 'node_modules', '@openai', 'codex'));
  return roots;
}

// Walk up from the package like Node's resolver. Both targets are tried, the running architecture first: only the
// platform package matching the installing npm's CPU is present, and that can differ from this process's.
function vendored(root, arch, { exists, realpath }) {
  let directory;
  try { directory = realpath(root); } catch { directory = root; }
  const targets = [arch, ...Object.keys(PLATFORMS).filter(key => key !== arch)].filter(key => PLATFORMS[key]).map(key => PLATFORMS[key]);
  for (;;) {
    if (path.basename(directory) !== 'node_modules') {
      for (const [name, triple] of targets) {
        const candidate = path.join(directory, 'node_modules', '@openai', name, 'vendor', triple, 'bin', 'codex.exe');
        if (exists(candidate)) return candidate;
      }
    }
    const parent = path.dirname(directory);
    if (parent === directory) return null;
    directory = parent;
  }
}

export function resolveCodexExecutable({ env = process.env, exists = fs.existsSync, read = readShim, realpath = fs.realpathSync,
  arch = process.arch, platform = process.platform, homeDir = os.homedir(), nativeMac = nativeMacExecutable } = {}) {
  const override = env.CLAUDE_CODEX_BRIDGE_CODEX_BIN;
  if (platform === 'darwin') return resolveMacExecutable({ env, override, exists, realpath, arch, homeDir, nativeMac });
  if (override) return exists(override) ? override : null;
  const directories = String(env.PATH ?? env.Path ?? env[Object.keys(env).find(key => key.toUpperCase() === 'PATH')] ?? '').split(platform === 'win32' ? ';' : path.delimiter).filter(Boolean);
  for (const directory of directories) {
    const direct = path.join(directory, 'codex.exe');
    if (exists(direct)) return direct;
    if (!exists(path.join(directory, 'codex.cmd'))) continue;
    for (const root of packageRoots(directory, read)) {
      const found = vendored(root, arch, { exists, realpath });
      if (found) return found;
    }
  }
  return null;
}

// Accept real executable Mach-O/universal images, never a shell or node shim.
// Symlinks are resolved first so Homebrew and npm links can be inspected safely.
const MACHO = new Set(['cffaedfe', 'feedfacf', 'cefaedfe', 'feedface', 'cafebabe', 'bebafeca', 'cafebabf', 'bfbafeca']);
export function nativeMacExecutable(filename) {
  let fd;
  try {
    const stat = fs.statSync(filename);
    if (!stat.isFile()) return false;
    fs.accessSync(filename, fs.constants.X_OK);
    fd = fs.openSync(filename, 'r');
    const magic = Buffer.alloc(4);
    return fs.readSync(fd, magic, 0, 4, 0) === 4 && MACHO.has(magic.toString('hex'));
  } catch { return false; }
  finally { if (fd !== undefined) fs.closeSync(fd); }
}

function resolveMacExecutable({ env, override, exists, realpath, arch, homeDir, nativeMac }) {
  const native = filename => {
    try { const resolved = realpath(filename); return path.posix.isAbsolute(resolved) && nativeMac(resolved) ? resolved : null; }
    catch { return null; }
  };
  // An explicit invalid override is an error condition, never a license to use
  // another installation or home. Match Windows' no-fallback override contract.
  if (override) return path.posix.isAbsolute(override) ? native(override) : null;
  const directories = String(env.PATH ?? env.Path ?? '').split(':').filter(directory => path.posix.isAbsolute(directory));
  const targets = [arch, ...['arm64', 'x64'].filter(value => value !== arch)].filter(value => ['arm64', 'x64'].includes(value));
  for (const directory of directories) {
    const direct = path.posix.join(directory, 'codex');
    const executable = native(direct);
    if (executable) return executable;
    // npm exposes bin/codex.js through a symlink. Search only conventional
    // package ancestors; do not parse or execute the wrapper as shell code.
    const roots = [path.posix.join(directory, 'node_modules/@openai/codex'),
      path.posix.join(path.posix.dirname(directory), 'lib/node_modules/@openai/codex')];
    try { roots.unshift(path.posix.dirname(path.posix.dirname(realpath(direct)))); } catch {}
    for (const root of roots) {
      let current;
      try { current = realpath(root); } catch { current = root; }
      for (;;) {
        if (path.posix.basename(current) !== 'node_modules') {
          for (const cpu of targets) {
            const triple = cpu === 'arm64' ? 'aarch64-apple-darwin' : 'x86_64-apple-darwin';
            for (const packageRoot of [path.posix.join(current, `node_modules/@openai/codex-darwin-${cpu}`), current]) {
              for (const leaf of ['bin/codex', 'codex/codex']) {
                const candidate = path.posix.join(packageRoot, 'vendor', triple, leaf);
                if (exists(candidate)) { const found = native(candidate); if (found) return found; }
              }
            }
          }
        }
        const parent = path.posix.dirname(current);
        if (parent === current) break;
        current = parent;
      }
    }
  }
  for (const filename of ['/Applications/Codex.app/Contents/Resources/codex',
    path.posix.join(homeDir.replaceAll('\\', '/'), 'Applications/Codex.app/Contents/Resources/codex')]) {
    const found = native(filename); if (found) return found;
  }
  return null;
}
