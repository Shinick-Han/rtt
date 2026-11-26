// Tests for the 0.3.1 single npm package manifest, build-npm staging target, and sync-version (S-T1).
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

import { TARGETS } from '../scripts/build-npm.mjs';
import { syncVersions } from '../scripts/sync-version.mjs';

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');

test('S-T1: root package.json matches S-1 single-package contract with no install scripts', () => {
  const pkg = JSON.parse(fs.readFileSync(path.join(REPO_ROOT, 'package.json'), 'utf8'));

  assert.equal(pkg.name, '@bitefoundry/rtt');
  assert.equal(pkg.license, 'MIT');
  assert.deepEqual(pkg.os, ['win32']);
  assert.deepEqual(pkg.cpu, ['x64']);
  assert.deepEqual(pkg.engines, { node: '>=18' });
  assert.deepEqual(pkg.bin, { rtt: 'bin/rtt.exe' });
  assert.deepEqual(pkg.files, ['bin/rtt.exe', 'README.md', 'LICENSE']);
  assert.equal(pkg.optionalDependencies, undefined);
  assert.equal(pkg.repository, undefined);

  const scripts = pkg.scripts ?? {};
  for (const forbidden of ['preinstall', 'install', 'postinstall', 'prepare']) {
    assert.equal(
      scripts[forbidden],
      undefined,
      `package.json scripts must not define "${forbidden}"`,
    );
  }

  // S-2 deleted files must not exist
  assert.equal(fs.existsSync(path.join(REPO_ROOT, 'bin', 'rtt.js')), false);
  assert.equal(fs.existsSync(path.join(REPO_ROOT, 'scripts', 'postinstall.mjs')), false);
  assert.equal(fs.existsSync(path.join(REPO_ROOT, 'npm')), false);
});

test('S-T1: build-npm.mjs targets repo-root bin/rtt.exe', () => {
  assert.deepEqual(Object.keys(TARGETS), ['x86_64-pc-windows-msvc']);
  assert.equal(TARGETS['x86_64-pc-windows-msvc'].source, 'rtt.exe');
  assert.equal(TARGETS['x86_64-pc-windows-msvc'].destination, 'bin/rtt.exe');
});

test('S-T1: sync-version --check passes on repo root alone and fails on mismatch', () => {
  const cliOk = spawnSync(
    process.execPath,
    [path.join(REPO_ROOT, 'scripts', 'sync-version.mjs'), '--check'],
    { cwd: REPO_ROOT, encoding: 'utf8' },
  );
  assert.equal(cliOk.status, 0, `expected --check pass; stderr=${cliOk.stderr}`);

  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'rtt-sync-version-'));
  try {
    fs.writeFileSync(
      path.join(tmp, 'Cargo.toml'),
      '[workspace]\nmembers = []\n\n[workspace.package]\nversion = "0.3.1"\n',
    );
    fs.writeFileSync(
      path.join(tmp, 'package.json'),
      `${JSON.stringify({ name: '@bitefoundry/rtt', version: '0.3.0' }, null, 2)}\n`,
    );

    const checkRes = syncVersions({ rootDir: tmp, check: true });
    assert.equal(checkRes.version, '0.3.1');
    assert.equal(checkRes.changed, 1);
    assert.deepEqual(checkRes.outOfDate, ['package.json']);
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});

test('S-T1: sync-version --check accepts CRLF manifest and preserves CRLF when writing', () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'rtt-sync-version-crlf-'));
  try {
    fs.writeFileSync(
      path.join(tmp, 'Cargo.toml'),
      '[workspace]\r\nmembers = []\r\n\r\n[workspace.package]\r\nversion = "0.3.1"\r\n',
    );
    const okCrlf = `${JSON.stringify({ name: '@bitefoundry/rtt', version: '0.3.1' }, null, 2)}\n`.replace(
      /\n/g,
      '\r\n',
    );
    fs.writeFileSync(path.join(tmp, 'package.json'), okCrlf);

    const okRes = syncVersions({ rootDir: tmp, check: true });
    assert.equal(okRes.version, '0.3.1');
    assert.equal(okRes.changed, 0);
    assert.deepEqual(okRes.outOfDate, []);

    const oldCrlf = `${JSON.stringify({ name: '@bitefoundry/rtt', version: '0.3.0' }, null, 2)}\n`.replace(
      /\n/g,
      '\r\n',
    );
    fs.writeFileSync(path.join(tmp, 'package.json'), oldCrlf);
    const writeRes = syncVersions({ rootDir: tmp, check: false });
    assert.equal(writeRes.changed, 1);
    const written = fs.readFileSync(path.join(tmp, 'package.json'), 'utf8');
    assert.ok(written.includes('\r\n'), 'expected CRLF line endings to be preserved');
    assert.equal(written, okCrlf);
    assert.equal(syncVersions({ rootDir: tmp, check: true }).changed, 0);
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});
