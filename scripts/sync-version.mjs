#!/usr/bin/env node
// Sync the version from Cargo.toml ([workspace.package]) to the root and platform package.json files.
// Ported from @bitefoundry/notion (scripts/sync-version.mjs).
//
// Usage:
//   node scripts/sync-version.mjs           # update files in place
//   node scripts/sync-version.mjs --check   # exit 1 if anything is out of date

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const DEFAULT_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');

export function readCargoVersion(rootDir = DEFAULT_ROOT) {
  const cargoToml = path.join(rootDir, 'Cargo.toml');
  const text = fs.readFileSync(cargoToml, 'utf8');

  // Only read the [workspace.package] table; dependency tables may also have versions.
  const section = text.match(/^\[workspace\.package\]([\s\S]*?)(?=^\[|$(?![\s\S]))/m);
  if (!section) throw new Error(`could not find [workspace.package] in ${cargoToml}`);

  const version = section[1].match(/^\s*version\s*=\s*"([^"]+)"\s*$/m);
  if (!version) throw new Error(`could not find workspace.package.version in ${cargoToml}`);

  return version[1];
}

function normalizeLf(text) {
  return text.replace(/\r\n/g, '\n');
}

function readJson(file) {
  return JSON.parse(fs.readFileSync(file, 'utf8'));
}

function writeJson(file, data) {
  const nextLf = `${JSON.stringify(data, null, 2)}\n`;
  const current = fs.readFileSync(file, 'utf8');
  if (normalizeLf(current) === nextLf) return false;
  const eol = current.includes('\r\n') ? '\r\n' : '\n';
  const next = eol === '\n' ? nextLf : nextLf.replace(/\n/g, eol);
  fs.writeFileSync(file, next);
  return true;
}

export function syncVersions({ rootDir = DEFAULT_ROOT, check = false } = {}) {
  const version = readCargoVersion(rootDir);

  if (!/^\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?$/.test(version)) {
    throw new Error(`Cargo.toml version "${version}" is not a valid semver version`);
  }

  const files = [path.join(rootDir, 'package.json')];

  const npmDir = path.join(rootDir, 'npm');
  if (fs.existsSync(npmDir)) {
    for (const entry of fs.readdirSync(npmDir, { withFileTypes: true })) {
      if (!entry.isDirectory()) continue;
      const manifest = path.join(npmDir, entry.name, 'package.json');
      if (fs.existsSync(manifest)) files.push(manifest);
    }
  }

  let changed = 0;
  let stale = 0;
  const outOfDate = [];

  for (const file of files) {
    const data = readJson(file);
    const previous = data.version;

    data.version = version;

    // The root package pins every platform package to the same version.
    if (data.optionalDependencies) {
      for (const name of Object.keys(data.optionalDependencies)) {
        data.optionalDependencies[name] = version;
      }
    }

    if (previous !== version) stale += 1;

    if (check) {
      const serialized = `${JSON.stringify(data, null, 2)}\n`;
      if (normalizeLf(fs.readFileSync(file, 'utf8')) !== serialized) {
        outOfDate.push(path.relative(rootDir, file));
        changed += 1;
      }
      continue;
    }

    if (writeJson(file, data)) {
      console.log(
        `[sync-version] ${path.relative(rootDir, file)}: ${previous ?? '(none)'} -> ${version}`,
      );
      changed += 1;
    }
  }

  return { version, changed, stale, outOfDate };
}

function main() {
  const check = process.argv.includes('--check');
  const result = syncVersions({ rootDir: DEFAULT_ROOT, check });

  if (check) {
    if (result.changed > 0) {
      for (const rel of result.outOfDate) {
        console.error(`[sync-version] out of date: ${rel}`);
      }
      console.error(
        `[sync-version] ${result.changed} file(s) need updating; run node scripts/sync-version.mjs`,
      );
      process.exitCode = 1;
    } else {
      console.log(`[sync-version] all package versions are ${result.version}`);
    }
    return;
  }

  if (result.changed === 0) {
    console.log(`[sync-version] all package versions already ${result.version}`);
  } else {
    console.log(
      `[sync-version] updated ${result.changed} file(s) to ${result.version} (${result.stale} version changes)`,
    );
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    main();
  } catch (error) {
    console.error(`[sync-version] ${error.message}`);
    process.exit(1);
  }
}
