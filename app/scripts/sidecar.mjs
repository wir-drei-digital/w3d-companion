// Builds `w3d` and puts it where Tauri picks up the external binary:
// src-tauri/binaries/w3d-cli-<target triple>. Runs before `tauri build` and
// `tauri dev`. Release unless Tauri builds for debugging.
import { execFileSync } from 'node:child_process';
import { copyFileSync, chmodSync, mkdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..', '..');
const debug = process.env.TAURI_ENV_DEBUG === 'true' || process.argv.includes('--debug');
const triple =
  process.env.TAURI_ENV_TARGET_TRIPLE ||
  execFileSync('rustc', ['--print', 'host-tuple'], { encoding: 'utf8' }).trim();
const windows = triple.includes('windows');

const args = ['build', '-p', 'w3d-cli', '--target', triple];
if (!debug) args.push('--release');
execFileSync('cargo', args, { cwd: root, stdio: 'inherit' });

const ext = windows ? '.exe' : '';
const built = join(root, 'target', triple, debug ? 'debug' : 'release', `w3d${ext}`);
const dest = join(root, 'app', 'src-tauri', 'binaries', `w3d-cli-${triple}${ext}`);
mkdirSync(dirname(dest), { recursive: true });
copyFileSync(built, dest);
if (!windows) chmodSync(dest, 0o755);
console.log(`w3d -> ${dest}`);
