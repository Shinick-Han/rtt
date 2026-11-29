#!/usr/bin/env node
// Enforce rtt-tui normal workspace crate dependency boundary (refactor-plan A-1, A-5).
//
// Usage:
//   node scripts/check-deps.mjs

import { execFileSync } from 'node:child_process';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const DEFAULT_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');

export const ALLOWED_RTT_TUI_WORKSPACE_DEPS = [
  'rtt-core',
  'rtt-runtime',
  'rtt-session-core',
  'rtt-uicommon',
];

const ALLOWED_SET = new Set(ALLOWED_RTT_TUI_WORKSPACE_DEPS);

export function loadCargoMetadata(rootDir = DEFAULT_ROOT) {
  const stdout = execFileSync(
    'cargo',
    ['metadata', '--format-version', '1', '--no-deps'],
    {
      cwd: rootDir,
      encoding: 'utf8',
      maxBuffer: 64 * 1024 * 1024,
    },
  );
  return JSON.parse(stdout);
}

export function checkRttTuiDeps(metadata) {
  const pkg = metadata.packages.find((p) => p.name === 'rtt-tui');
  if (!pkg) {
    throw new Error('package "rtt-tui" not found in cargo metadata');
  }

  const normalRttDeps = [
    ...new Set(
      pkg.dependencies
        .filter((dep) => dep.kind === null && dep.name.startsWith('rtt-'))
        .map((dep) => dep.name),
    ),
  ].sort();

  const disallowed = normalRttDeps.filter((name) => !ALLOWED_SET.has(name));
  return { normalRttDeps, disallowed };
}

function main() {
  const metadata = loadCargoMetadata(DEFAULT_ROOT);
  const { normalRttDeps, disallowed } = checkRttTuiDeps(metadata);

  if (disallowed.length > 0) {
    for (const name of disallowed) {
      console.error(`[check-deps] disallowed normal rtt-tui dependency: ${name}`);
    }
    console.error(
      `[check-deps] allowed normal rtt-* dependencies for rtt-tui: ${ALLOWED_RTT_TUI_WORKSPACE_DEPS.join(', ')}`,
    );
    process.exitCode = 1;
    return;
  }

  console.log(`[check-deps] rtt-tui normal rtt-* deps OK (${normalRttDeps.join(', ')})`);
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    main();
  } catch (error) {
    console.error(`[check-deps] ${error.message}`);
    process.exit(1);
  }
}
