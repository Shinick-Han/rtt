#!/usr/bin/env node
'use strict';

// Ported from @bitefoundry/notion (bin/notion.js).
const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const path = require('node:path');

const PLATFORM_PACKAGES = {
  'win32-x64': '@bitefoundry/rtt-win32-x64',
};

function resolveBinary() {
  if (process.env.RTT_BIN_PATH && fs.existsSync(process.env.RTT_BIN_PATH)) {
    return process.env.RTT_BIN_PATH;
  }

  const binaryName = process.platform === 'win32' ? 'rtt.exe' : 'rtt';
  const localLinked = path.join(__dirname, binaryName);
  if (fs.existsSync(localLinked)) {
    return localLinked;
  }

  const key = `${process.platform}-${process.arch}`;
  const pkgName = PLATFORM_PACKAGES[key];
  if (!pkgName) {
    console.error(
      `[@bitefoundry/rtt] Unsupported platform: ${key}. Supported: ${Object.keys(PLATFORM_PACKAGES).join(', ')}`,
    );
    process.exit(1);
  }

  try {
    const pkgJsonPath = require.resolve(`${pkgName}/package.json`);
    const candidate = path.join(path.dirname(pkgJsonPath), 'bin', binaryName);
    if (fs.existsSync(candidate)) {
      return candidate;
    }
  } catch {
    // Fall through to helpful diagnostic error below.
  }

  console.error(
    `[@bitefoundry/rtt] Could not locate prebuilt binary from optional dependency "${pkgName}".\n` +
      `Try reinstalling without --omit=optional.`,
  );
  process.exit(1);
}

const binPath = resolveBinary();
const result = spawnSync(binPath, process.argv.slice(2), { stdio: 'inherit' });

if (result.error) {
  console.error(`[@bitefoundry/rtt] Failed to launch ${binPath}: ${result.error.message}`);
  process.exit(1);
}

if (result.signal) {
  process.kill(process.pid, result.signal);
}

process.exit(result.status ?? 0);
