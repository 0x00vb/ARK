import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import test from 'node:test';

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const git = (cwd, ...args) => execFileSync('git', ['-C', cwd, '-c', 'user.name=t', '-c', 'user.email=t@t', ...args], { encoding: 'utf8' }).trim();

function fixture(markerFor) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'ark-verify-'));
  const source = path.join(root, 'source');
  fs.mkdirSync(path.join(source, 'scripts'), { recursive: true });
  fs.copyFileSync(path.join(repo, 'scripts/verify-release.sh'), path.join(source, 'scripts/verify-release.sh'));
  fs.writeFileSync(path.join(source, 'scripts/check-version.sh'), '#!/bin/sh\nexit 0\n', { mode: 0o755 });
  fs.writeFileSync(path.join(source, 'scripts/ci.sh'), `#!/bin/sh\necho ci >> "${root}/log"\n`, { mode: 0o755 });
  git(source, 'init', '-q');
  git(source, 'add', '-A');
  git(source, 'commit', '-q', '-m', 'v1');
  git(source, 'tag', 'v1');
  const remote = path.join(root, 'remote.git');
  git(root, 'clone', '-q', '--bare', source, remote);
  const bin = path.join(root, 'bin');
  fs.mkdirSync(bin);
  fs.writeFileSync(path.join(bin, 'cargo'), `#!/bin/sh\necho "cargo $*" >> "${root}/log"\n`, { mode: 0o755 });
  const target = path.join(root, 'target');
  fs.mkdirSync(target);
  if (markerFor) fs.writeFileSync(path.join(target, 'ci-passed-tree'), markerFor === 'tag' ? git(source, 'rev-parse', 'v1^{tree}') : 'another-tree');
  const run = (...args) => {
    const result = spawnSync('/bin/sh', [path.join(source, 'scripts/verify-release.sh'), ...args], {
      encoding: 'utf8', timeout: 30000,
      env: { PATH: `${bin}:${process.env.PATH}`, HOME: root, TMPDIR: root, CARGO_TARGET_DIR: target, ARK_RELEASE_VERIFY_DIR: path.join(root, 'verify') },
    });
    const log = fs.existsSync(path.join(root, 'log')) ? fs.readFileSync(path.join(root, 'log'), 'utf8').trim().split('\n') : [];
    return { ...result, log };
  };
  return { run, remote, cleanup: () => fs.rmSync(root, { recursive: true, force: true }) };
}

test('--quick builds the clone and skips ci.sh when the tag tree already passed it', () => {
  const f = fixture('tag');
  try {
    const r = f.run('--quick', 'v1', f.remote);
    assert.equal(r.status, 0, r.stderr);
    assert.deepEqual(r.log, ['cargo build --workspace --all-targets --locked']);
  } finally { f.cleanup(); }
});

test('--quick runs everything for another tree or no record, and a plain run always does', () => {
  for (const [marker, args] of [['other', ['--quick']], [null, ['--quick']], ['tag', []]]) {
    const f = fixture(marker);
    try {
      const r = f.run(...args, 'v1', f.remote);
      assert.equal(r.status, 0, r.stderr);
      assert.deepEqual(r.log, ['ci']);
    } finally { f.cleanup(); }
  }
});
