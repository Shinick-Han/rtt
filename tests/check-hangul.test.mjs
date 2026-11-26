// Tests for scripts/check-hangul.mjs (en-plan L-4).
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

import { checkContent, checkHangul } from '../scripts/check-hangul.mjs';

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const SCRIPT_PATH = path.join(REPO_ROOT, 'scripts', 'check-hangul.mjs');

function writeTree(rootDir, files) {
  for (const [rel, content] of Object.entries(files)) {
    const full = path.join(rootDir, rel);
    fs.mkdirSync(path.dirname(full), { recursive: true });
    fs.writeFileSync(full, content, 'utf8');
  }
}

function withTempRepo(files, fn) {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'rtt-check-hangul-'));
  try {
    writeTree(tmp, files);
    return fn(tmp);
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
}

test('L-4: scans default target file sets and skips crates/*/tests and non-target files', () => {
  withTempRepo(
    {
      'README.md': '# RTT\nEnglish only.\n',
      'package.json': '{"name": "@bitefoundry/rtt"}\n',
      'scripts/helper.mjs': 'export const ok = true;\n',
      'scripts/helper.js': 'module.exports = 1;\n',
      'scripts/helper.ps1': 'Write-Host "ok"\n',
      'crates/demo/README.md': '# Demo\n',
      'crates/demo/src/lib.rs': 'pub fn hello() -> &\'static str { "hello" }\n',
      'crates/demo/examples/run.rs': 'fn main() {}\n',
      // Should be skipped:
      'crates/demo/tests/integration.rs': 'const X: &str = "테스트 한글";\n',
      'crates/demo/prompts/sys.txt': '한국어 프롬프트\n',
      'docs/plan.md': '한국어 내부 문서\n',
      'reports/W3-en.md': '한국어 보고서\n',
      'probes/g-ui/src/main.rs': 'const P: &str = "프로브";\n',
    },
    (tmp) => {
      const res = checkHangul({ rootDir: tmp });
      assert.equal(res.filesScanned, 8);
      assert.deepEqual(res.violations, []);
    },
  );
});

test('L-4: detects Hangul syllables, Jamo, and Compatibility Jamo', () => {
  const content = [
    'const OK: &str = "Hello";',
    'const SYLLABLE: &str = "가나다";',
    'const JAMO: &str = "\u1100";',
    'const COMPAT: &str = "ㅂ";',
  ].join('\n');

  const violations = checkContent(content, 'crates/demo/src/lib.rs');
  assert.equal(violations.length, 3);
  assert.deepEqual(
    violations.map((v) => v.line),
    [2, 3, 4],
  );
});

test('L-4: skips from top-level #[cfg(test)] to EOF in .rs, but keeps checking after indented #[cfg(test)]', () => {
  const content = [
    'pub struct S;',
    'impl S {',
    '    #[cfg(test)]',
    '    fn helper() {}',
    '    pub fn prod_msg() -> &\'static str { "프로덕션 한글" }',
    '}',
    '#[cfg(test)]',
    'mod tests {',
    '    const SAMPLE: &str = "테스트 한글 허용";',
    '}',
  ].join('\n');

  const violations = checkContent(content, 'crates/demo/src/lib.rs');
  assert.equal(violations.length, 1);
  assert.equal(violations[0].line, 5);
  assert.equal(violations[0].kind, 'hangul');
});

test('L-4: allows T-10 inline hangul-ok and begin/end blocks with non-empty reasons', () => {
  const rs = [
    'const KEY: char = \'ㅂ\'; // hangul-ok: B-3 Korean IME alias for q',
    '// hangul-ok-begin: B-4 Windows Live Captions UIA labels',
    'const SETTINGS: &str = "설정";',
    'const PREFS: &str = "기본 설정";',
    '// hangul-ok-end',
    'const CLEAN: &str = "Settings";',
  ].join('\n');

  assert.deepEqual(checkContent(rs, 'crates/demo/src/lib.rs'), []);

  const md = 'Press `ㅂ` to quit. <!-- hangul-ok: B-3 Korean IME alias -->\n';
  assert.deepEqual(checkContent(md, 'README.md'), []);

  const ps1 = '$x = "한글" # hangul-ok: sample test\n';
  assert.deepEqual(checkContent(ps1, 'scripts/test.ps1'), []);
});

test('L-4: rejects empty reasons and unmatched begin/end markers', () => {
  const emptyInline = checkContent('const X: &str = "한글"; // hangul-ok:', 'crates/a/src/lib.rs');
  assert.equal(emptyInline.length, 1);
  assert.equal(emptyInline[0].kind, 'empty-reason');

  const noColonInline = checkContent('const X: &str = "한글"; // hangul-ok', 'crates/a/src/lib.rs');
  assert.equal(noColonInline.length, 1);
  assert.equal(noColonInline[0].kind, 'empty-reason');

  const emptyBegin = checkContent(
    '// hangul-ok-begin:   \nconst X: &str = "한글";\n// hangul-ok-end\n',
    'crates/a/src/lib.rs',
  );
  assert.equal(emptyBegin.length, 1);
  assert.equal(emptyBegin[0].kind, 'empty-reason');

  const unclosedBegin = checkContent(
    '// hangul-ok-begin: B-4 Windows text\nconst X: &str = "설정";\n',
    'crates/a/src/lib.rs',
  );
  assert.equal(unclosedBegin.length, 1);
  assert.equal(unclosedBegin[0].kind, 'unclosed-begin');
  assert.equal(unclosedBegin[0].line, 1);

  const unmatchedEnd = checkContent('const OK: &str = "hi";\n// hangul-ok-end\n', 'crates/a/src/lib.rs');
  assert.equal(unmatchedEnd.length, 1);
  assert.equal(unmatchedEnd[0].kind, 'unmatched-end');
  assert.equal(unmatchedEnd[0].line, 2);

  const nestedBegin = checkContent(
    '// hangul-ok-begin: outer\n// hangul-ok-begin: inner\n// hangul-ok-end\n',
    'crates/a/src/lib.rs',
  );
  assert.equal(nestedBegin.length, 1);
  assert.equal(nestedBegin[0].kind, 'unmatched-begin');
  assert.equal(nestedBegin[0].line, 2);

  const hangulOnEnd = checkContent(
    '// hangul-ok-begin: B-4 sample\nconst A: &str = "설정";\nconst B: &str = "위반"; // hangul-ok-end\n',
    'crates/a/src/lib.rs',
  );
  assert.equal(hangulOnEnd.length, 1);
  assert.equal(hangulOnEnd[0].kind, 'hangul');
  assert.equal(hangulOnEnd[0].line, 3);
});

test('L-4: restricts scan to passed paths and respects target file kinds', () => {
  withTempRepo(
    {
      'crates/clean/src/lib.rs': 'pub const OK: &str = "clean";\n',
      'crates/clean/tests/t.rs': 'const TEST: &str = "무시됨";\n',
      'crates/dirty/src/lib.rs': 'pub const BAD: &str = "위반";\n',
      'crates/dirty/examples/ex.rs': 'fn main() { println!("예제 위반"); }\n',
    },
    (tmp) => {
      const cleanOnly = checkHangul({ rootDir: tmp, paths: ['crates/clean'] });
      assert.equal(cleanOnly.filesScanned, 1);
      assert.deepEqual(cleanOnly.violations, []);

      const dirtyOnly = checkHangul({ rootDir: tmp, paths: ['crates/dirty'] });
      assert.equal(dirtyOnly.filesScanned, 2);
      assert.equal(dirtyOnly.violations.length, 2);

      const singleFile = checkHangul({ rootDir: tmp, paths: ['crates/dirty/src/lib.rs'] });
      assert.equal(singleFile.filesScanned, 1);
      assert.equal(singleFile.violations.length, 1);
      assert.equal(singleFile.violations[0].path, 'crates/dirty/src/lib.rs');
    },
  );
});

test('L-4: CLI reports violations with exit 1 and passes clean targets with exit 0', () => {
  const selfCheck = spawnSync(
    process.execPath,
    [SCRIPT_PATH, 'scripts/check-hangul.mjs'],
    { cwd: REPO_ROOT, encoding: 'utf8' },
  );
  assert.equal(selfCheck.status, 0, `expected self-check pass; stderr=${selfCheck.stderr}`);
  assert.match(selfCheck.stdout, /\[check-hangul\] no Hangul in 1 files/);

  withTempRepo(
    {
      'bad.rs': 'const MSG: &str = "오류";\n',
      'good.rs': 'const MSG: &str = "Error";\n',
      'tests/ignored.rs': 'const T: &str = "테스트";\n',
    },
    (tmp) => {
      const failRun = spawnSync(process.execPath, [SCRIPT_PATH, tmp], {
        cwd: REPO_ROOT,
        encoding: 'utf8',
      });
      assert.equal(failRun.status, 1);
      assert.match(failRun.stderr, /bad\.rs:1: const MSG: &str = "오류";/);
      assert.match(failRun.stderr, /1 violation\(s\)/);

      const passRun = spawnSync(process.execPath, [SCRIPT_PATH, path.join(tmp, 'good.rs')], {
        cwd: REPO_ROOT,
        encoding: 'utf8',
      });
      assert.equal(passRun.status, 0, `stderr=${passRun.stderr}`);
      assert.match(passRun.stdout, /\[check-hangul\] no Hangul in 1 files/);
    },
  );
});
