#!/usr/bin/env node
// Guard against unintended Hangul in user-facing source, docs, and scripts (en-plan L-4).
//
// Usage:
//   node scripts/check-hangul.mjs                 # scan default repository targets
//   node scripts/check-hangul.mjs <path...>       # scan matching target files under given paths

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const DEFAULT_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');

// Hangul Syllables (AC00-D7A3), Hangul Jamo (1100-11FF), Compatibility Jamo (3130-318F).
export const HANGUL_RE = /[\uAC00-\uD7A3\u1100-\u11FF\u3130-\u318F]/;

const CFG_TEST_LINE_RE = /^#\[cfg\(test\)\]/;
const BEGIN_MARKER_RE = /(?:^|\s)(?:\/\/|#|<!--)\s*hangul-ok-begin\b(.*)$/;
const END_MARKER_RE = /(?:^|\s)(?:\/\/|#|<!--)\s*hangul-ok-end\b(.*)$/;
const INLINE_MARKER_RE = /(?:^|\s)(?:\/\/|#|<!--)\s*hangul-ok\b(?!-begin\b|-end\b)(.*)$/;

const IGNORED_DIRS = new Set(['.git', 'node_modules', 'target']);

function toPosix(p) {
  return p.split(path.sep).join('/');
}

export function isTargetRelativePath(relPosix) {
  return (
    /^crates\/[^/]+\/src\/.+\.rs$/.test(relPosix) ||
    /^crates\/[^/]+\/examples\/.+\.rs$/.test(relPosix) ||
    relPosix === 'README.md' ||
    /^crates\/[^/]+\/README\.md$/.test(relPosix) ||
    /^scripts\/.+\.(mjs|js|ps1)$/.test(relPosix) ||
    relPosix === 'package.json'
  );
}

function isExternalTargetFile(absPath) {
  const posix = toPosix(absPath);
  const base = path.basename(absPath);
  if (base === 'README.md' || base === 'package.json') return true;
  if (/\.(mjs|js|ps1)$/.test(base)) return true;
  if (/\.rs$/.test(base)) {
    const parts = posix.split('/');
    return !parts.includes('tests');
  }
  return false;
}

function isInsideDir(rootDir, candidate) {
  const rel = path.relative(rootDir, candidate);
  return rel === '' || (!rel.startsWith('..') && !path.isAbsolute(rel));
}

function walkFiles(dir, onFile) {
  if (!fs.existsSync(dir)) return;
  const entries = fs.readdirSync(dir, { withFileTypes: true });
  entries.sort((a, b) => a.name.localeCompare(b.name));
  for (const entry of entries) {
    if (entry.isDirectory()) {
      if (IGNORED_DIRS.has(entry.name)) continue;
      walkFiles(path.join(dir, entry.name), onFile);
    } else if (entry.isFile()) {
      onFile(path.join(dir, entry.name));
    }
  }
}

export function collectTargetFiles({ rootDir = DEFAULT_ROOT, paths = [] } = {}) {
  const absRoot = path.resolve(rootDir);
  const seen = new Map();

  const addIfMatching = (absFile) => {
    const resolved = path.resolve(absFile);
    if (isInsideDir(absRoot, resolved)) {
      const relPosix = toPosix(path.relative(absRoot, resolved));
      if (isTargetRelativePath(relPosix)) {
        seen.set(resolved, relPosix);
      }
    } else if (isExternalTargetFile(resolved)) {
      seen.set(resolved, toPosix(resolved));
    }
  };

  if (paths.length === 0) {
    for (const rootFile of ['README.md', 'package.json']) {
      const full = path.join(absRoot, rootFile);
      if (fs.existsSync(full) && fs.statSync(full).isFile()) {
        addIfMatching(full);
      }
    }
    for (const dirName of ['crates', 'scripts']) {
      walkFiles(path.join(absRoot, dirName), addIfMatching);
    }
  } else {
    for (const rawPath of paths) {
      const absTarget = path.isAbsolute(rawPath)
        ? path.resolve(rawPath)
        : path.resolve(absRoot, rawPath);
      if (!fs.existsSync(absTarget)) {
        throw new Error(`path not found: ${rawPath}`);
      }
      const stat = fs.statSync(absTarget);
      if (stat.isFile()) {
        addIfMatching(absTarget);
      } else if (stat.isDirectory()) {
        walkFiles(absTarget, addIfMatching);
      }
    }
  }

  return [...seen.entries()]
    .map(([absPath, displayPath]) => ({ absPath, displayPath }))
    .sort((a, b) => a.displayPath.localeCompare(b.displayPath));
}

function extractReason(rawTail) {
  const cleaned = rawTail.replace(/-->\s*$/, '').trim();
  if (!cleaned.startsWith(':')) return '';
  return cleaned.slice(1).trim();
}

export function checkContent(content, displayPath) {
  const isRust = displayPath.endsWith('.rs');
  const lines = content.replace(/\r\n/g, '\n').replace(/\r/g, '\n').split('\n');
  const violations = [];
  let blockOpen = null;

  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i];
    const lineNum = i + 1;

    if (isRust && CFG_TEST_LINE_RE.test(line)) {
      break;
    }

    const beginMatch = line.match(BEGIN_MARKER_RE);
    if (beginMatch) {
      const reason = extractReason(beginMatch[1]);
      if (!reason) {
        violations.push({
          path: displayPath,
          line: lineNum,
          text: `${line} (empty hangul-ok-begin reason)`,
          kind: 'empty-reason',
        });
      }
      if (blockOpen) {
        violations.push({
          path: displayPath,
          line: lineNum,
          text: `${line} (nested hangul-ok-begin; previous opened at line ${blockOpen.line})`,
          kind: 'unmatched-begin',
        });
      } else {
        blockOpen = { line: lineNum, text: line };
      }
      continue;
    }

    const endMatch = line.match(END_MARKER_RE);
    if (endMatch) {
      if (!blockOpen) {
        violations.push({
          path: displayPath,
          line: lineNum,
          text: `${line} (unmatched hangul-ok-end)`,
          kind: 'unmatched-end',
        });
      } else {
        blockOpen = null;
      }
      if (HANGUL_RE.test(line)) {
        violations.push({
          path: displayPath,
          line: lineNum,
          text: line,
          kind: 'hangul',
        });
      }
      continue;
    }

    const inlineMatch = line.match(INLINE_MARKER_RE);
    if (inlineMatch) {
      const reason = extractReason(inlineMatch[1]);
      if (!reason) {
        violations.push({
          path: displayPath,
          line: lineNum,
          text: `${line} (empty hangul-ok reason)`,
          kind: 'empty-reason',
        });
      }
      continue;
    }

    if (blockOpen) {
      continue;
    }

    if (HANGUL_RE.test(line)) {
      violations.push({
        path: displayPath,
        line: lineNum,
        text: line,
        kind: 'hangul',
      });
    }
  }

  if (blockOpen) {
    violations.push({
      path: displayPath,
      line: blockOpen.line,
      text: `${blockOpen.text} (unclosed hangul-ok-begin)`,
      kind: 'unclosed-begin',
    });
  }

  return violations;
}

export function checkHangul({ rootDir = DEFAULT_ROOT, paths = [] } = {}) {
  const files = collectTargetFiles({ rootDir, paths });
  const violations = [];

  for (const file of files) {
    const content = fs.readFileSync(file.absPath, 'utf8');
    violations.push(...checkContent(content, file.displayPath));
  }

  return { filesScanned: files.length, violations };
}

function main() {
  const cliPaths = process.argv.slice(2).map((p) => (path.isAbsolute(p) ? p : path.resolve(process.cwd(), p)));
  const { filesScanned, violations } = checkHangul({
    rootDir: DEFAULT_ROOT,
    paths: cliPaths,
  });

  if (violations.length > 0) {
    for (const v of violations) {
      console.error(`${v.path}:${v.line}: ${v.text}`);
    }
    console.error(`[check-hangul] ${violations.length} violation(s) in ${filesScanned} files`);
    process.exitCode = 1;
    return;
  }

  console.log(`[check-hangul] no Hangul in ${filesScanned} files`);
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    main();
  } catch (error) {
    console.error(`[check-hangul] ${error.message}`);
    process.exit(1);
  }
}
