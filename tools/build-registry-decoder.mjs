import { execFileSync } from 'node:child_process';
import { copyFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join, resolve } from 'node:path';

const target = 'target/registry-audio';
const flags = [
  '--remap-path-prefix=' + resolve(process.cwd()) + '=/feather',
  '--remap-path-prefix=' + resolve(process.env.CARGO_HOME ?? join(homedir(), '.cargo')) + '=/cargo',
  '--remap-path-prefix=' + resolve(process.env.RUSTUP_HOME ?? join(homedir(), '.rustup')) + '=/rustup'
];
execFileSync('cargo', [
  'rustc', '--locked', '--release', '--manifest-path', 'registry/decoder/Cargo.toml',
  '--target', 'wasm32-unknown-unknown', '--target-dir', target,
  '--', '-C', 'link-arg=--max-memory=67108864'
], { stdio: 'inherit', windowsHide: true, env: { ...process.env, CARGO_ENCODED_RUSTFLAGS: flags.join('\x1f') } });
copyFileSync(target + '/wasm32-unknown-unknown/release/feather_registry_audio.wasm',
  'registry/theme-audio.wasm');
