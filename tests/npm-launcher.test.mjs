// Ported from @bitefoundry/notion (tests/npm-launcher.test.mjs) and extended for N-T1 and N-T2.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

import { runPostinstall } from '../scripts/postinstall.mjs';
import { syncVersions } from '../scripts/sync-version.mjs';

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const POSTINSTALL_SRC = path.join(REPO_ROOT, 'scripts', 'postinstall.mjs');

function makeSimulatedGlobalInstall(rootDir, platform = process.platform, arch = process.arch) {
  const scopeDir = path.join(rootDir, 'node_modules', '@bitefoundry');
  const mainPkg = path.join(scopeDir, 'rtt');
  const platPkg = path.join(scopeDir, `rtt-${platform}-${arch}`);
  const dotBin = path.join(rootDir, 'node_modules', '.bin');

  fs.mkdirSync(path.join(mainPkg, 'bin'), { recursive: true });
  fs.mkdirSync(path.join(mainPkg, 'scripts'), { recursive: true });
  fs.mkdirSync(path.join(platPkg, 'bin'), { recursive: true });
  fs.mkdirSync(dotBin, { recursive: true });

  fs.writeFileSync(
    path.join(mainPkg, 'package.json'),
    JSON.stringify({ name: '@bitefoundry/rtt', version: '0.0.0-test' }),
  );
  fs.writeFileSync(
    path.join(platPkg, 'package.json'),
    JSON.stringify({ name: `@bitefoundry/rtt-${platform}-${arch}`, version: '0.0.0-test' }),
  );

  fs.writeFileSync(path.join(mainPkg, 'bin', 'rtt.js'), '// fallback js launcher\n');
  fs.copyFileSync(POSTINSTALL_SRC, path.join(mainPkg, 'scripts', 'postinstall.mjs'));

  const binaryName = platform === 'win32' ? 'rtt.exe' : 'rtt';
  const binaryBytes = 'FAKE-NATIVE-RTT-BINARY';
  fs.writeFileSync(path.join(platPkg, 'bin', binaryName), binaryBytes);

  if (platform === 'win32') {
    // Global prefix shims (rootDir/rtt.cmd, rootDir/rtt.ps1, rootDir/rtt)
    fs.writeFileSync(
      path.join(rootDir, 'rtt.cmd'),
      '@ECHO off\r\nnode "%~dp0\\node_modules\\@bitefoundry\\rtt\\bin\\rtt.js" %*\r\n',
    );
    fs.writeFileSync(
      path.join(rootDir, 'rtt.ps1'),
      '#!/usr/bin/env pwsh\n& node "$basedir/node_modules/@bitefoundry/rtt/bin/rtt.js" $args\n',
    );
    fs.writeFileSync(
      path.join(rootDir, 'rtt'),
      '#!/bin/sh\nexec node "$basedir/node_modules/@bitefoundry/rtt/bin/rtt.js" "$@"\n',
    );
    // Local .bin shim
    fs.writeFileSync(
      path.join(dotBin, 'rtt.cmd'),
      '@ECHO off\r\nnode "%~dp0\\..\\@bitefoundry\\rtt\\bin\\rtt.js" %*\r\n',
    );
  }

  return { mainPkg, platPkg, dotBin, binaryBytes };
}

test('N-T1: runPostinstall skips inside development repository', () => {
  const result = runPostinstall({ pkgRoot: REPO_ROOT });
  assert.deepEqual(result, { skipped: true, reason: 'dev_repo' });
});

test('N-T1: runPostinstall links native binary and rewrites rtt.cmd, rtt.ps1, rtt shims in simulated global prefix', () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'rtt-postinstall-'));
  try {
    const { mainPkg, dotBin, binaryBytes } = makeSimulatedGlobalInstall(tmp);
    const result = runPostinstall({
      pkgRoot: mainPkg,
      env: { ...process.env, npm_config_global: 'true', npm_config_prefix: tmp },
    });
    assert.equal(result.skipped, false);
    assert.equal(result.linked, 1);

    if (process.platform === 'win32') {
      assert.equal(
        fs.readFileSync(path.join(mainPkg, 'bin', 'rtt.exe'), 'utf8'),
        binaryBytes,
      );

      const cmdContent = fs.readFileSync(path.join(tmp, 'rtt.cmd'), 'utf8');
      assert.ok(cmdContent.includes('rtt.exe'), `expected rewritten global cmd shim: ${cmdContent}`);
      assert.ok(!/\bnode(\.exe)?\b/i.test(cmdContent), `cmd shim must not invoke node: ${cmdContent}`);
      assert.ok(!cmdContent.toLowerCase().includes('rtt.js'), `cmd shim must not invoke rtt.js: ${cmdContent}`);

      const ps1Content = fs.readFileSync(path.join(tmp, 'rtt.ps1'), 'utf8');
      assert.ok(ps1Content.includes('rtt.exe'), `expected rewritten ps1 shim: ${ps1Content}`);
      assert.ok(!/\bnode(\.exe)?\b/i.test(ps1Content), `ps1 shim must not invoke node: ${ps1Content}`);
      assert.ok(!ps1Content.toLowerCase().includes('rtt.js'), `ps1 shim must not invoke rtt.js: ${ps1Content}`);

      const shContent = fs.readFileSync(path.join(tmp, 'rtt'), 'utf8');
      assert.ok(shContent.includes('rtt.exe'), `expected rewritten POSIX shim: ${shContent}`);
      assert.ok(!/\bnode(\.exe)?\b/i.test(shContent), `POSIX shim must not invoke node: ${shContent}`);
      assert.ok(!shContent.toLowerCase().includes('rtt.js'), `POSIX shim must not invoke rtt.js: ${shContent}`);

      const dotBinCmd = fs.readFileSync(path.join(dotBin, 'rtt.cmd'), 'utf8');
      assert.ok(dotBinCmd.includes('rtt.exe'), `expected rewritten .bin cmd shim: ${dotBinCmd}`);
    } else {
      assert.equal(
        fs.readFileSync(path.join(mainPkg, 'bin', 'rtt.js'), 'utf8'),
        binaryBytes,
      );
    }
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});

test('N-T1: postinstall does not fail installation when a shim is read-only/locked', () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'rtt-postinstall-locked-'));
  const cmdPath = path.join(tmp, 'rtt.cmd');
  try {
    const { mainPkg } = makeSimulatedGlobalInstall(tmp);
    if (process.platform === 'win32') {
      fs.chmodSync(cmdPath, 0o444);
    }
    const res = spawnSync(process.execPath, [path.join(mainPkg, 'scripts', 'postinstall.mjs')], {
      encoding: 'utf8',
      env: { ...process.env, npm_config_global: 'true', npm_config_prefix: tmp },
    });
    assert.equal(res.status, 0, `postinstall must never fail install; stderr=${res.stderr}`);
  } finally {
    if (process.platform === 'win32' && fs.existsSync(cmdPath)) {
      try {
        fs.chmodSync(cmdPath, 0o666);
      } catch {
        // Ignore cleanup permission restore errors.
      }
    }
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});

test('N-T1: postinstall main-module check executes when invoked via symlinked/junction path', (t) => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'rtt-postinstall-symlink-'));
  try {
    const { mainPkg, binaryBytes } = makeSimulatedGlobalInstall(tmp);
    const realScript = path.join(mainPkg, 'scripts', 'postinstall.mjs');
    let invokedScript = path.join(tmp, 'symlinked-postinstall.mjs');

    try {
      fs.symlinkSync(realScript, invokedScript);
    } catch (err) {
      if (process.platform === 'win32' && err && err.code === 'EPERM') {
        const junctionDir = path.join(tmp, 'linked-pkg');
        try {
          fs.symlinkSync(mainPkg, junctionDir, 'junction');
          invokedScript = path.join(junctionDir, 'scripts', 'postinstall.mjs');
        } catch (jErr) {
          if (jErr && jErr.code === 'EPERM') {
            t.skip('Windows symlink creation requires Developer Mode or Administrator privileges (EPERM)');
            return;
          }
          throw jErr;
        }
      } else {
        throw err;
      }
    }

    const res = spawnSync(process.execPath, [invokedScript], { encoding: 'utf8' });
    assert.equal(res.status, 0, `stderr: ${res.stderr}`);

    if (process.platform === 'win32') {
      assert.equal(
        fs.readFileSync(path.join(mainPkg, 'bin', 'rtt.exe'), 'utf8'),
        binaryBytes,
      );
    } else {
      assert.equal(
        fs.readFileSync(path.join(mainPkg, 'bin', 'rtt.js'), 'utf8'),
        binaryBytes,
      );
    }
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});

test('N-T2: sync-version --check passes on repo and fails on mismatched manifest', () => {
  const cliOk = spawnSync(process.execPath, [path.join(REPO_ROOT, 'scripts', 'sync-version.mjs'), '--check'], {
    cwd: REPO_ROOT,
    encoding: 'utf8',
  });
  assert.equal(cliOk.status, 0, `expected --check pass; stderr=${cliOk.stderr}`);

  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'rtt-sync-version-'));
  try {
    fs.mkdirSync(path.join(tmp, 'npm', 'rtt-win32-x64'), { recursive: true });
    fs.writeFileSync(
      path.join(tmp, 'Cargo.toml'),
      '[workspace]\nmembers = []\n\n[workspace.package]\nversion = "0.3.0"\n',
    );
    fs.writeFileSync(
      path.join(tmp, 'package.json'),
      `${JSON.stringify({ name: '@bitefoundry/rtt', version: '0.2.0', optionalDependencies: { '@bitefoundry/rtt-win32-x64': '0.2.0' } }, null, 2)}\n`,
    );
    fs.writeFileSync(
      path.join(tmp, 'npm', 'rtt-win32-x64', 'package.json'),
      `${JSON.stringify({ name: '@bitefoundry/rtt-win32-x64', version: '0.3.0' }, null, 2)}\n`,
    );

    const checkRes = syncVersions({ rootDir: tmp, check: true });
    assert.equal(checkRes.version, '0.3.0');
    assert.equal(checkRes.changed, 1);
    assert.deepEqual(checkRes.outOfDate, ['package.json']);
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});

test('N-T2: sync-version --check accepts CRLF manifests and preserves CRLF when writing', () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'rtt-sync-version-crlf-'));
  try {
    fs.mkdirSync(path.join(tmp, 'npm', 'rtt-win32-x64'), { recursive: true });
    fs.writeFileSync(
      path.join(tmp, 'Cargo.toml'),
      '[workspace]\r\nmembers = []\r\n\r\n[workspace.package]\r\nversion = "0.3.0"\r\n',
    );
    const rootOkCrlf = `${JSON.stringify({ name: '@bitefoundry/rtt', version: '0.3.0', optionalDependencies: { '@bitefoundry/rtt-win32-x64': '0.3.0' } }, null, 2)}\n`.replace(/\n/g, '\r\n');
    const platOkCrlf = `${JSON.stringify({ name: '@bitefoundry/rtt-win32-x64', version: '0.3.0' }, null, 2)}\n`.replace(/\n/g, '\r\n');
    fs.writeFileSync(path.join(tmp, 'package.json'), rootOkCrlf);
    fs.writeFileSync(path.join(tmp, 'npm', 'rtt-win32-x64', 'package.json'), platOkCrlf);

    const okRes = syncVersions({ rootDir: tmp, check: true });
    assert.equal(okRes.version, '0.3.0');
    assert.equal(okRes.changed, 0);
    assert.deepEqual(okRes.outOfDate, []);

    // Writing an outdated CRLF manifest preserves CRLF line endings.
    const rootOldCrlf = `${JSON.stringify({ name: '@bitefoundry/rtt', version: '0.2.0', optionalDependencies: { '@bitefoundry/rtt-win32-x64': '0.2.0' } }, null, 2)}\n`.replace(/\n/g, '\r\n');
    fs.writeFileSync(path.join(tmp, 'package.json'), rootOldCrlf);
    const writeRes = syncVersions({ rootDir: tmp, check: false });
    assert.equal(writeRes.changed, 1);
    const written = fs.readFileSync(path.join(tmp, 'package.json'), 'utf8');
    assert.ok(written.includes('\r\n'), 'expected CRLF line endings to be preserved');
    assert.equal(written, rootOkCrlf);
    assert.equal(syncVersions({ rootDir: tmp, check: true }).changed, 0);
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});
