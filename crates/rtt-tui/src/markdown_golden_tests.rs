//! Golden output tests and I-1 lockstep invariant for Markdown summary rendering
//! (`docs/mdrender-plan.md` C-2, M1/M2).

use crate::chrome::StyledSpanLine;
use crate::selection::SelectableLines;
use crate::theme::Theme;

const INPUT_EMPTY: &str = "";
const INPUT_ONLY_BLANKS: &str = "   \n\t\n\n  ";
const INPUT_HEADINGS_1_TO_6: &str = "# H1\n## H2\n### H3\n#### H4\n##### H5\n###### H6";
const INPUT_HEADING_EDGES: &str = "####### seven\n#nospace\n#\n##\tTabbed heading";
const INPUT_EMPTY_HEADINGS_AND_BLANKS: &str = "Before\n\n#\n\n##   \nAfter\n\n#";
const INPUT_BULLET_HYPHEN: &str = "- First hyphen bullet item that wraps across multiple lines";
const INPUT_BULLET_ASTERISK: &str =
    "* Second asterisk bullet item that wraps across multiple lines";
const INPUT_BULLET_UNICODE: &str = "• Third unicode bullet item that wraps across multiple lines";
const INPUT_BULLET_SPACES: &str = "-\n-   \n-   extra spaces after marker";
// hangul-ok-begin: golden test fixtures and expected dumps for Korean markdown wrapping (mdrender-plan M1)
const INPUT_KOREAN_NO_SPACE: &str = "공백없이길게이어지는한국어요약문장줄바꿈테스트";
const INPUT_KOREAN_WITH_SPACES: &str =
    "회의 요약 결과를 화면과 선택 복사에서 같은 줄로 맞춘다\n- 핵심 결정 사항을 한국어 글머리표로 정리";
const INPUT_BLANKS_AND_INDENTED_BULLET: &str =
    "\n\n  \nFirst line\n\n\n\nSecond line\n\n   - indented bullet wraps nicely\n\n\n";
const INPUT_CRLF_AND_NUMBERED: &str =
    "## CRLF Heading\r\n1. First numbered item\r\n\r\n- Bullet after CRLF blank\r\n";
const INPUT_SAMPLE_SUMMARY: &str = "\
## Overview
The team reviewed the v0.5 release checklist and agreed on a two-day buffer for final QA.

## Decisions
- Move the release deployment to Thursday at 15:00 UTC.
- Keep staging infrastructure spend under $450 per month.

## Action items
- Alex: Publish the migration checklist before 17:00 UTC.
- Sam: Verify backup restore latency on the staging database.";

const CASES: &[(&str, usize)] = &[
    // INPUT_EMPTY
    (INPUT_EMPTY, 0),
    (INPUT_EMPTY, 1),
    (INPUT_EMPTY, 5),
    (INPUT_EMPTY, 6),
    (INPUT_EMPTY, 7),
    (INPUT_EMPTY, 20),
    (INPUT_EMPTY, 40),
    (INPUT_EMPTY, 80),
    // INPUT_ONLY_BLANKS
    (INPUT_ONLY_BLANKS, 0),
    (INPUT_ONLY_BLANKS, 1),
    (INPUT_ONLY_BLANKS, 5),
    (INPUT_ONLY_BLANKS, 6),
    (INPUT_ONLY_BLANKS, 7),
    (INPUT_ONLY_BLANKS, 20),
    (INPUT_ONLY_BLANKS, 40),
    (INPUT_ONLY_BLANKS, 80),
    // INPUT_HEADINGS_1_TO_6
    (INPUT_HEADINGS_1_TO_6, 0),
    (INPUT_HEADINGS_1_TO_6, 1),
    (INPUT_HEADINGS_1_TO_6, 5),
    (INPUT_HEADINGS_1_TO_6, 6),
    (INPUT_HEADINGS_1_TO_6, 7),
    (INPUT_HEADINGS_1_TO_6, 20),
    (INPUT_HEADINGS_1_TO_6, 40),
    (INPUT_HEADINGS_1_TO_6, 80),
    // INPUT_HEADING_EDGES
    (INPUT_HEADING_EDGES, 0),
    (INPUT_HEADING_EDGES, 1),
    (INPUT_HEADING_EDGES, 5),
    (INPUT_HEADING_EDGES, 6),
    (INPUT_HEADING_EDGES, 7),
    (INPUT_HEADING_EDGES, 20),
    (INPUT_HEADING_EDGES, 40),
    (INPUT_HEADING_EDGES, 80),
    // INPUT_EMPTY_HEADINGS_AND_BLANKS
    (INPUT_EMPTY_HEADINGS_AND_BLANKS, 0),
    (INPUT_EMPTY_HEADINGS_AND_BLANKS, 1),
    (INPUT_EMPTY_HEADINGS_AND_BLANKS, 5),
    (INPUT_EMPTY_HEADINGS_AND_BLANKS, 6),
    (INPUT_EMPTY_HEADINGS_AND_BLANKS, 7),
    (INPUT_EMPTY_HEADINGS_AND_BLANKS, 20),
    (INPUT_EMPTY_HEADINGS_AND_BLANKS, 40),
    (INPUT_EMPTY_HEADINGS_AND_BLANKS, 80),
    // INPUT_BULLET_HYPHEN
    (INPUT_BULLET_HYPHEN, 0),
    (INPUT_BULLET_HYPHEN, 1),
    (INPUT_BULLET_HYPHEN, 5),
    (INPUT_BULLET_HYPHEN, 6),
    (INPUT_BULLET_HYPHEN, 7),
    (INPUT_BULLET_HYPHEN, 20),
    (INPUT_BULLET_HYPHEN, 40),
    (INPUT_BULLET_HYPHEN, 80),
    // INPUT_BULLET_ASTERISK
    (INPUT_BULLET_ASTERISK, 0),
    (INPUT_BULLET_ASTERISK, 1),
    (INPUT_BULLET_ASTERISK, 5),
    (INPUT_BULLET_ASTERISK, 6),
    (INPUT_BULLET_ASTERISK, 7),
    (INPUT_BULLET_ASTERISK, 20),
    (INPUT_BULLET_ASTERISK, 40),
    (INPUT_BULLET_ASTERISK, 80),
    // INPUT_BULLET_UNICODE
    (INPUT_BULLET_UNICODE, 0),
    (INPUT_BULLET_UNICODE, 1),
    (INPUT_BULLET_UNICODE, 5),
    (INPUT_BULLET_UNICODE, 6),
    (INPUT_BULLET_UNICODE, 7),
    (INPUT_BULLET_UNICODE, 20),
    (INPUT_BULLET_UNICODE, 40),
    (INPUT_BULLET_UNICODE, 80),
    // INPUT_BULLET_SPACES
    (INPUT_BULLET_SPACES, 0),
    (INPUT_BULLET_SPACES, 1),
    (INPUT_BULLET_SPACES, 5),
    (INPUT_BULLET_SPACES, 6),
    (INPUT_BULLET_SPACES, 7),
    (INPUT_BULLET_SPACES, 20),
    (INPUT_BULLET_SPACES, 40),
    (INPUT_BULLET_SPACES, 80),
    // INPUT_KOREAN_NO_SPACE
    (INPUT_KOREAN_NO_SPACE, 0),
    (INPUT_KOREAN_NO_SPACE, 1),
    (INPUT_KOREAN_NO_SPACE, 5),
    (INPUT_KOREAN_NO_SPACE, 6),
    (INPUT_KOREAN_NO_SPACE, 7),
    (INPUT_KOREAN_NO_SPACE, 20),
    (INPUT_KOREAN_NO_SPACE, 40),
    (INPUT_KOREAN_NO_SPACE, 80),
    // INPUT_KOREAN_WITH_SPACES
    (INPUT_KOREAN_WITH_SPACES, 0),
    (INPUT_KOREAN_WITH_SPACES, 1),
    (INPUT_KOREAN_WITH_SPACES, 5),
    (INPUT_KOREAN_WITH_SPACES, 6),
    (INPUT_KOREAN_WITH_SPACES, 7),
    (INPUT_KOREAN_WITH_SPACES, 20),
    (INPUT_KOREAN_WITH_SPACES, 40),
    (INPUT_KOREAN_WITH_SPACES, 80),
    // INPUT_BLANKS_AND_INDENTED_BULLET
    (INPUT_BLANKS_AND_INDENTED_BULLET, 0),
    (INPUT_BLANKS_AND_INDENTED_BULLET, 1),
    (INPUT_BLANKS_AND_INDENTED_BULLET, 5),
    (INPUT_BLANKS_AND_INDENTED_BULLET, 6),
    (INPUT_BLANKS_AND_INDENTED_BULLET, 7),
    (INPUT_BLANKS_AND_INDENTED_BULLET, 20),
    (INPUT_BLANKS_AND_INDENTED_BULLET, 40),
    (INPUT_BLANKS_AND_INDENTED_BULLET, 80),
    // INPUT_CRLF_AND_NUMBERED
    (INPUT_CRLF_AND_NUMBERED, 0),
    (INPUT_CRLF_AND_NUMBERED, 1),
    (INPUT_CRLF_AND_NUMBERED, 5),
    (INPUT_CRLF_AND_NUMBERED, 6),
    (INPUT_CRLF_AND_NUMBERED, 7),
    (INPUT_CRLF_AND_NUMBERED, 20),
    (INPUT_CRLF_AND_NUMBERED, 40),
    (INPUT_CRLF_AND_NUMBERED, 80),
    // INPUT_SAMPLE_SUMMARY
    (INPUT_SAMPLE_SUMMARY, 0),
    (INPUT_SAMPLE_SUMMARY, 1),
    (INPUT_SAMPLE_SUMMARY, 5),
    (INPUT_SAMPLE_SUMMARY, 6),
    (INPUT_SAMPLE_SUMMARY, 7),
    (INPUT_SAMPLE_SUMMARY, 20),
    (INPUT_SAMPLE_SUMMARY, 40),
    (INPUT_SAMPLE_SUMMARY, 80),
];
const EXPECTED_SCREEN: &[&[&str]] = &[
    // case 0 (width=0)
    &[],
    // case 1 (width=1)
    &[],
    // case 2 (width=5)
    &[],
    // case 3 (width=6)
    &[],
    // case 4 (width=7)
    &[],
    // case 5 (width=20)
    &[],
    // case 6 (width=40)
    &[],
    // case 7 (width=80)
    &[],
    // case 8 (width=0)
    &[],
    // case 9 (width=1)
    &[],
    // case 10 (width=5)
    &[],
    // case 11 (width=6)
    &[],
    // case 12 (width=7)
    &[],
    // case 13 (width=20)
    &[],
    // case 14 (width=40)
    &[],
    // case 15 (width=80)
    &[],
    // case 16 (width=0)
    &[],
    // case 17 (width=1)
    &[
        "H|H", "H|1", "H|H", "H|2", "H|H", "H|3", "H|H", "H|4", "H|H", "H|5", "H|H", "H|6",
    ],
    // case 18 (width=5)
    &["H|H1", "H|H2", "H|H3", "H|H4", "H|H5", "H|H6"],
    // case 19 (width=6)
    &["H|H1", "H|H2", "H|H3", "H|H4", "H|H5", "H|H6"],
    // case 20 (width=7)
    &["H|H1", "H|H2", "H|H3", "H|H4", "H|H5", "H|H6"],
    // case 21 (width=20)
    &["H|H1", "H|H2", "H|H3", "H|H4", "H|H5", "H|H6"],
    // case 22 (width=40)
    &["H|H1", "H|H2", "H|H3", "H|H4", "H|H5", "H|H6"],
    // case 23 (width=80)
    &["H|H1", "H|H2", "H|H3", "H|H4", "H|H5", "H|H6"],
    // case 24 (width=0)
    &[],
    // case 25 (width=1)
    &[
        "B|#", "B|#", "B|#", "B|#", "B|#", "B|#", "B|#", "B|s", "B|e", "B|v", "B|e", "B|n", "B|#",
        "B|n", "B|o", "B|s", "B|p", "B|a", "B|c", "B|e", "H|T", "H|a", "H|b", "H|b", "H|e", "H|d",
        "H|h", "H|e", "H|a", "H|d", "H|i", "H|n", "H|g",
    ],
    // case 26 (width=5)
    &[
        "B|#####", "B|##", "B|seven", "B|#nosp", "B|ace", "H|Tabbe", "H|d", "H|headi", "H|ng",
    ],
    // case 27 (width=6)
    &[
        "B|######", "B|#", "B|seven", "B|#nospa", "B|ce", "H|Tabbed", "H|headin", "H|g",
    ],
    // case 28 (width=7)
    &[
        "B|#######",
        "B|seven",
        "B|#nospac",
        "B|e",
        "H|Tabbed",
        "H|heading",
    ],
    // case 29 (width=20)
    &["B|####### seven", "B|#nospace", "H|Tabbed heading"],
    // case 30 (width=40)
    &["B|####### seven", "B|#nospace", "H|Tabbed heading"],
    // case 31 (width=80)
    &["B|####### seven", "B|#nospace", "H|Tabbed heading"],
    // case 32 (width=0)
    &[],
    // case 33 (width=1)
    &[
        "B|B", "B|e", "B|f", "B|o", "B|r", "B|e", "", "B|A", "B|f", "B|t", "B|e", "B|r",
    ],
    // case 34 (width=5)
    &["B|Befor", "B|e", "", "B|After"],
    // case 35 (width=6)
    &["B|Before", "", "B|After"],
    // case 36 (width=7)
    &["B|Before", "", "B|After"],
    // case 37 (width=20)
    &["B|Before", "", "B|After"],
    // case 38 (width=40)
    &["B|Before", "", "B|After"],
    // case 39 (width=80)
    &["B|Before", "", "B|After"],
    // case 40 (width=0)
    &[
        "B|- F", "B|i", "B|r", "B|s", "B|t", "B|h", "B|y", "B|p", "B|h", "B|e", "B|n", "B|b",
        "B|u", "B|l", "B|l", "B|e", "B|t", "B|i", "B|t", "B|e", "B|m", "B|t", "B|h", "B|a", "B|t",
        "B|w", "B|r", "B|a", "B|p", "B|s", "B|a", "B|c", "B|r", "B|o", "B|s", "B|s", "B|m", "B|u",
        "B|l", "B|t", "B|i", "B|p", "B|l", "B|e", "B|l", "B|i", "B|n", "B|e", "B|s",
    ],
    // case 41 (width=1)
    &[
        "B|- F", "B|i", "B|r", "B|s", "B|t", "B|h", "B|y", "B|p", "B|h", "B|e", "B|n", "B|b",
        "B|u", "B|l", "B|l", "B|e", "B|t", "B|i", "B|t", "B|e", "B|m", "B|t", "B|h", "B|a", "B|t",
        "B|w", "B|r", "B|a", "B|p", "B|s", "B|a", "B|c", "B|r", "B|o", "B|s", "B|s", "B|m", "B|u",
        "B|l", "B|t", "B|i", "B|p", "B|l", "B|e", "B|l", "B|i", "B|n", "B|e", "B|s",
    ],
    // case 42 (width=5)
    &[
        "B|- First",
        "B|hyphe",
        "B|n",
        "B|bulle",
        "B|t",
        "B|item",
        "B|that",
        "B|wraps",
        "B|acros",
        "B|s",
        "B|multi",
        "B|ple",
        "B|lines",
    ],
    // case 43 (width=6)
    &[
        "B|- First",
        "B|hyphen",
        "B|bullet",
        "B|item",
        "B|that",
        "B|wraps",
        "B|across",
        "B|multip",
        "B|le",
        "B|lines",
    ],
    // case 44 (width=7)
    &[
        "B|- First",
        "B|  hyphe",
        "B|  n",
        "B|  bulle",
        "B|  t",
        "B|  item",
        "B|  that",
        "B|  wraps",
        "B|  acros",
        "B|  s",
        "B|  multi",
        "B|  ple",
        "B|  lines",
    ],
    // case 45 (width=20)
    &[
        "B|- First hyphen",
        "B|  bullet item that",
        "B|  wraps across",
        "B|  multiple lines",
    ],
    // case 46 (width=40)
    &[
        "B|- First hyphen bullet item that wraps",
        "B|  across multiple lines",
    ],
    // case 47 (width=80)
    &["B|- First hyphen bullet item that wraps across multiple lines"],
    // case 48 (width=0)
    &[
        "B|* S", "B|e", "B|c", "B|o", "B|n", "B|d", "B|a", "B|s", "B|t", "B|e", "B|r", "B|i",
        "B|s", "B|k", "B|b", "B|u", "B|l", "B|l", "B|e", "B|t", "B|i", "B|t", "B|e", "B|m", "B|t",
        "B|h", "B|a", "B|t", "B|w", "B|r", "B|a", "B|p", "B|s", "B|a", "B|c", "B|r", "B|o", "B|s",
        "B|s", "B|m", "B|u", "B|l", "B|t", "B|i", "B|p", "B|l", "B|e", "B|l", "B|i", "B|n", "B|e",
        "B|s",
    ],
    // case 49 (width=1)
    &[
        "B|* S", "B|e", "B|c", "B|o", "B|n", "B|d", "B|a", "B|s", "B|t", "B|e", "B|r", "B|i",
        "B|s", "B|k", "B|b", "B|u", "B|l", "B|l", "B|e", "B|t", "B|i", "B|t", "B|e", "B|m", "B|t",
        "B|h", "B|a", "B|t", "B|w", "B|r", "B|a", "B|p", "B|s", "B|a", "B|c", "B|r", "B|o", "B|s",
        "B|s", "B|m", "B|u", "B|l", "B|t", "B|i", "B|p", "B|l", "B|e", "B|l", "B|i", "B|n", "B|e",
        "B|s",
    ],
    // case 50 (width=5)
    &[
        "B|* Secon",
        "B|d",
        "B|aster",
        "B|isk",
        "B|bulle",
        "B|t",
        "B|item",
        "B|that",
        "B|wraps",
        "B|acros",
        "B|s",
        "B|multi",
        "B|ple",
        "B|lines",
    ],
    // case 51 (width=6)
    &[
        "B|* Second",
        "B|asteri",
        "B|sk",
        "B|bullet",
        "B|item",
        "B|that",
        "B|wraps",
        "B|across",
        "B|multip",
        "B|le",
        "B|lines",
    ],
    // case 52 (width=7)
    &[
        "B|* Secon",
        "B|  d",
        "B|  aster",
        "B|  isk",
        "B|  bulle",
        "B|  t",
        "B|  item",
        "B|  that",
        "B|  wraps",
        "B|  acros",
        "B|  s",
        "B|  multi",
        "B|  ple",
        "B|  lines",
    ],
    // case 53 (width=20)
    &[
        "B|* Second asterisk",
        "B|  bullet item that",
        "B|  wraps across",
        "B|  multiple lines",
    ],
    // case 54 (width=40)
    &[
        "B|* Second asterisk bullet item that wraps",
        "B|  across multiple lines",
    ],
    // case 55 (width=80)
    &["B|* Second asterisk bullet item that wraps across multiple lines"],
    // case 56 (width=0)
    &[
        "B|• T", "B|h", "B|i", "B|r", "B|d", "B|u", "B|n", "B|i", "B|c", "B|o", "B|d", "B|e",
        "B|b", "B|u", "B|l", "B|l", "B|e", "B|t", "B|i", "B|t", "B|e", "B|m", "B|t", "B|h", "B|a",
        "B|t", "B|w", "B|r", "B|a", "B|p", "B|s", "B|a", "B|c", "B|r", "B|o", "B|s", "B|s", "B|m",
        "B|u", "B|l", "B|t", "B|i", "B|p", "B|l", "B|e", "B|l", "B|i", "B|n", "B|e", "B|s",
    ],
    // case 57 (width=1)
    &[
        "B|• T", "B|h", "B|i", "B|r", "B|d", "B|u", "B|n", "B|i", "B|c", "B|o", "B|d", "B|e",
        "B|b", "B|u", "B|l", "B|l", "B|e", "B|t", "B|i", "B|t", "B|e", "B|m", "B|t", "B|h", "B|a",
        "B|t", "B|w", "B|r", "B|a", "B|p", "B|s", "B|a", "B|c", "B|r", "B|o", "B|s", "B|s", "B|m",
        "B|u", "B|l", "B|t", "B|i", "B|p", "B|l", "B|e", "B|l", "B|i", "B|n", "B|e", "B|s",
    ],
    // case 58 (width=5)
    &[
        "B|• Third",
        "B|unico",
        "B|de",
        "B|bulle",
        "B|t",
        "B|item",
        "B|that",
        "B|wraps",
        "B|acros",
        "B|s",
        "B|multi",
        "B|ple",
        "B|lines",
    ],
    // case 59 (width=6)
    &[
        "B|• Third",
        "B|unicod",
        "B|e",
        "B|bullet",
        "B|item",
        "B|that",
        "B|wraps",
        "B|across",
        "B|multip",
        "B|le",
        "B|lines",
    ],
    // case 60 (width=7)
    &[
        "B|• Third",
        "B|  unico",
        "B|  de",
        "B|  bulle",
        "B|  t",
        "B|  item",
        "B|  that",
        "B|  wraps",
        "B|  acros",
        "B|  s",
        "B|  multi",
        "B|  ple",
        "B|  lines",
    ],
    // case 61 (width=20)
    &[
        "B|• Third unicode",
        "B|  bullet item that",
        "B|  wraps across",
        "B|  multiple lines",
    ],
    // case 62 (width=40)
    &[
        "B|• Third unicode bullet item that wraps",
        "B|  across multiple lines",
    ],
    // case 63 (width=80)
    &["B|• Third unicode bullet item that wraps across multiple lines"],
    // case 64 (width=0)
    &[
        "B|- e", "B|x", "B|t", "B|r", "B|a", "B|s", "B|p", "B|a", "B|c", "B|e", "B|s", "B|a",
        "B|f", "B|t", "B|e", "B|r", "B|m", "B|a", "B|r", "B|k", "B|e", "B|r",
    ],
    // case 65 (width=1)
    &[
        "B|-", "B|-", "B|- e", "B|x", "B|t", "B|r", "B|a", "B|s", "B|p", "B|a", "B|c", "B|e",
        "B|s", "B|a", "B|f", "B|t", "B|e", "B|r", "B|m", "B|a", "B|r", "B|k", "B|e", "B|r",
    ],
    // case 66 (width=5)
    &[
        "B|-",
        "B|-",
        "B|- extra",
        "B|space",
        "B|s",
        "B|after",
        "B|marke",
        "B|r",
    ],
    // case 67 (width=6)
    &["B|-", "B|-", "B|- extra", "B|spaces", "B|after", "B|marker"],
    // case 68 (width=7)
    &[
        "B|-",
        "B|-",
        "B|- extra",
        "B|  space",
        "B|  s",
        "B|  after",
        "B|  marke",
        "B|  r",
    ],
    // case 69 (width=20)
    &["B|-", "B|-", "B|- extra spaces after", "B|  marker"],
    // case 70 (width=40)
    &["B|-", "B|-", "B|- extra spaces after marker"],
    // case 71 (width=80)
    &["B|-", "B|-", "B|- extra spaces after marker"],
    // case 72 (width=0)
    &[],
    // case 73 (width=1)
    &[
        "B|공", "B|백", "B|없", "B|이", "B|길", "B|게", "B|이", "B|어", "B|지", "B|는", "B|한",
        "B|국", "B|어", "B|요", "B|약", "B|문", "B|장", "B|줄", "B|바", "B|꿈", "B|테", "B|스",
        "B|트",
    ],
    // case 74 (width=5)
    &[
        "B|공백", "B|없이", "B|길게", "B|이어", "B|지는", "B|한국", "B|어요", "B|약문", "B|장줄",
        "B|바꿈", "B|테스", "B|트",
    ],
    // case 75 (width=6)
    &[
        "B|공백없",
        "B|이길게",
        "B|이어지",
        "B|는한국",
        "B|어요약",
        "B|문장줄",
        "B|바꿈테",
        "B|스트",
    ],
    // case 76 (width=7)
    &[
        "B|공백없",
        "B|이길게",
        "B|이어지",
        "B|는한국",
        "B|어요약",
        "B|문장줄",
        "B|바꿈테",
        "B|스트",
    ],
    // case 77 (width=20)
    &[
        "B|공백없이길게이어지는",
        "B|한국어요약문장줄바꿈",
        "B|테스트",
    ],
    // case 78 (width=40)
    &["B|공백없이길게이어지는한국어요약문장줄바꿈", "B|테스트"],
    // case 79 (width=80)
    &["B|공백없이길게이어지는한국어요약문장줄바꿈테스트"],
    // case 80 (width=0)
    &[
        "B|- 핵", "B|심", "B|결", "B|정", "B|사", "B|항", "B|을", "B|한", "B|국", "B|어", "B|글",
        "B|머", "B|리", "B|표", "B|로", "B|정", "B|리",
    ],
    // case 81 (width=1)
    &[
        "B|회", "B|의", "B|요", "B|약", "B|결", "B|과", "B|를", "B|화", "B|면", "B|과", "B|선",
        "B|택", "B|복", "B|사", "B|에", "B|서", "B|같", "B|은", "B|줄", "B|로", "B|맞", "B|춘",
        "B|다", "B|- 핵", "B|심", "B|결", "B|정", "B|사", "B|항", "B|을", "B|한", "B|국", "B|어",
        "B|글", "B|머", "B|리", "B|표", "B|로", "B|정", "B|리",
    ],
    // case 82 (width=5)
    &[
        "B|회의",
        "B|요약",
        "B|결과",
        "B|를",
        "B|화면",
        "B|과",
        "B|선택",
        "B|복사",
        "B|에서",
        "B|같은",
        "B|줄로",
        "B|맞춘",
        "B|다",
        "B|- 핵심",
        "B|결정",
        "B|사항",
        "B|을",
        "B|한국",
        "B|어",
        "B|글머",
        "B|리표",
        "B|로",
        "B|정리",
    ],
    // case 83 (width=6)
    &[
        "B|회의",
        "B|요약",
        "B|결과를",
        "B|화면과",
        "B|선택",
        "B|복사에",
        "B|서",
        "B|같은",
        "B|줄로",
        "B|맞춘다",
        "B|- 핵심",
        "B|결정",
        "B|사항을",
        "B|한국어",
        "B|글머리",
        "B|표로",
        "B|정리",
    ],
    // case 84 (width=7)
    &[
        "B|회의",
        "B|요약",
        "B|결과를",
        "B|화면과",
        "B|선택",
        "B|복사에",
        "B|서 같은",
        "B|줄로",
        "B|맞춘다",
        "B|- 핵심",
        "B|  결정",
        "B|  사항",
        "B|  을",
        "B|  한국",
        "B|  어",
        "B|  글머",
        "B|  리표",
        "B|  로",
        "B|  정리",
    ],
    // case 85 (width=20)
    &[
        "B|회의 요약 결과를",
        "B|화면과 선택 복사에서",
        "B|같은 줄로 맞춘다",
        "B|- 핵심 결정 사항을",
        "B|  한국어 글머리표로",
        "B|  정리",
    ],
    // case 86 (width=40)
    &[
        "B|회의 요약 결과를 화면과 선택 복사에서",
        "B|같은 줄로 맞춘다",
        "B|- 핵심 결정 사항을 한국어 글머리표로",
        "B|  정리",
    ],
    // case 87 (width=80)
    &[
        "B|회의 요약 결과를 화면과 선택 복사에서 같은 줄로 맞춘다",
        "B|- 핵심 결정 사항을 한국어 글머리표로 정리",
    ],
    // case 88 (width=0)
    &[
        "B|- i", "B|n", "B|d", "B|e", "B|n", "B|t", "B|e", "B|d", "B|b", "B|u", "B|l", "B|l",
        "B|e", "B|t", "B|w", "B|r", "B|a", "B|p", "B|s", "B|n", "B|i", "B|c", "B|e", "B|l", "B|y",
    ],
    // case 89 (width=1)
    &[
        "B|F", "B|i", "B|r", "B|s", "B|t", "B|l", "B|i", "B|n", "B|e", "", "B|S", "B|e", "B|c",
        "B|o", "B|n", "B|d", "B|l", "B|i", "B|n", "B|e", "", "B|- i", "B|n", "B|d", "B|e", "B|n",
        "B|t", "B|e", "B|d", "B|b", "B|u", "B|l", "B|l", "B|e", "B|t", "B|w", "B|r", "B|a", "B|p",
        "B|s", "B|n", "B|i", "B|c", "B|e", "B|l", "B|y",
    ],
    // case 90 (width=5)
    &[
        "B|First",
        "B|line",
        "",
        "B|Secon",
        "B|d",
        "B|line",
        "",
        "B|- inden",
        "B|ted",
        "B|bulle",
        "B|t",
        "B|wraps",
        "B|nicel",
        "B|y",
    ],
    // case 91 (width=6)
    &[
        "B|First",
        "B|line",
        "",
        "B|Second",
        "B|line",
        "",
        "B|- indent",
        "B|ed",
        "B|bullet",
        "B|wraps",
        "B|nicely",
    ],
    // case 92 (width=7)
    &[
        "B|First",
        "B|line",
        "",
        "B|Second",
        "B|line",
        "",
        "B|- inden",
        "B|  ted",
        "B|  bulle",
        "B|  t",
        "B|  wraps",
        "B|  nicel",
        "B|  y",
    ],
    // case 93 (width=20)
    &[
        "B|First line",
        "",
        "B|Second line",
        "",
        "B|- indented bullet",
        "B|  wraps nicely",
    ],
    // case 94 (width=40)
    &[
        "B|First line",
        "",
        "B|Second line",
        "",
        "B|- indented bullet wraps nicely",
    ],
    // case 95 (width=80)
    &[
        "B|First line",
        "",
        "B|Second line",
        "",
        "B|- indented bullet wraps nicely",
    ],
    // case 96 (width=0)
    &[
        "B|- B", "B|u", "B|l", "B|l", "B|e", "B|t", "B|a", "B|f", "B|t", "B|e", "B|r", "B|C",
        "B|R", "B|L", "B|F", "B|b", "B|l", "B|a", "B|n", "B|k",
    ],
    // case 97 (width=1)
    &[
        "H|C", "H|R", "H|L", "H|F", "H|H", "H|e", "H|a", "H|d", "H|i", "H|n", "H|g", "B|1", "B|.",
        "B|F", "B|i", "B|r", "B|s", "B|t", "B|n", "B|u", "B|m", "B|b", "B|e", "B|r", "B|e", "B|d",
        "B|i", "B|t", "B|e", "B|m", "", "B|- B", "B|u", "B|l", "B|l", "B|e", "B|t", "B|a", "B|f",
        "B|t", "B|e", "B|r", "B|C", "B|R", "B|L", "B|F", "B|b", "B|l", "B|a", "B|n", "B|k",
    ],
    // case 98 (width=5)
    &[
        "H|CRLF",
        "H|Headi",
        "H|ng",
        "B|1.",
        "B|First",
        "B|numbe",
        "B|red",
        "B|item",
        "",
        "B|- Bulle",
        "B|t",
        "B|after",
        "B|CRLF",
        "B|blank",
    ],
    // case 99 (width=6)
    &[
        "H|CRLF",
        "H|Headin",
        "H|g",
        "B|1.",
        "B|First",
        "B|number",
        "B|ed",
        "B|item",
        "",
        "B|- Bullet",
        "B|after",
        "B|CRLF",
        "B|blank",
    ],
    // case 100 (width=7)
    &[
        "H|CRLF",
        "H|Heading",
        "B|1.",
        "B|First",
        "B|numbere",
        "B|d item",
        "",
        "B|- Bulle",
        "B|  t",
        "B|  after",
        "B|  CRLF",
        "B|  blank",
    ],
    // case 101 (width=20)
    &[
        "H|CRLF Heading",
        "B|1. First numbered",
        "B|item",
        "",
        "B|- Bullet after CRLF",
        "B|  blank",
    ],
    // case 102 (width=40)
    &[
        "H|CRLF Heading",
        "B|1. First numbered item",
        "",
        "B|- Bullet after CRLF blank",
    ],
    // case 103 (width=80)
    &[
        "H|CRLF Heading",
        "B|1. First numbered item",
        "",
        "B|- Bullet after CRLF blank",
    ],
    // case 104 (width=0)
    &[
        "B|- M", "B|o", "B|v", "B|e", "B|t", "B|h", "B|e", "B|r", "B|e", "B|l", "B|e", "B|a",
        "B|s", "B|e", "B|d", "B|e", "B|p", "B|l", "B|o", "B|y", "B|m", "B|e", "B|n", "B|t", "B|t",
        "B|o", "B|T", "B|h", "B|u", "B|r", "B|s", "B|d", "B|a", "B|y", "B|a", "B|t", "B|1", "B|5",
        "B|:", "B|0", "B|0", "B|U", "B|T", "B|C", "B|.", "B|- K", "B|e", "B|e", "B|p", "B|s",
        "B|t", "B|a", "B|g", "B|i", "B|n", "B|g", "B|i", "B|n", "B|f", "B|r", "B|a", "B|s", "B|t",
        "B|r", "B|u", "B|c", "B|t", "B|u", "B|r", "B|e", "B|s", "B|p", "B|e", "B|n", "B|d", "B|u",
        "B|n", "B|d", "B|e", "B|r", "B|$", "B|4", "B|5", "B|0", "B|p", "B|e", "B|r", "B|m", "B|o",
        "B|n", "B|t", "B|h", "B|.", "", "B|- A", "B|l", "B|e", "B|x", "B|:", "B|P", "B|u", "B|b",
        "B|l", "B|i", "B|s", "B|h", "B|t", "B|h", "B|e", "B|m", "B|i", "B|g", "B|r", "B|a", "B|t",
        "B|i", "B|o", "B|n", "B|c", "B|h", "B|e", "B|c", "B|k", "B|l", "B|i", "B|s", "B|t", "B|b",
        "B|e", "B|f", "B|o", "B|r", "B|e", "B|1", "B|7", "B|:", "B|0", "B|0", "B|U", "B|T", "B|C",
        "B|.", "B|- S", "B|a", "B|m", "B|:", "B|V", "B|e", "B|r", "B|i", "B|f", "B|y", "B|b",
        "B|a", "B|c", "B|k", "B|u", "B|p", "B|r", "B|e", "B|s", "B|t", "B|o", "B|r", "B|e", "B|l",
        "B|a", "B|t", "B|e", "B|n", "B|c", "B|y", "B|o", "B|n", "B|t", "B|h", "B|e", "B|s", "B|t",
        "B|a", "B|g", "B|i", "B|n", "B|g", "B|d", "B|a", "B|t", "B|a", "B|b", "B|a", "B|s", "B|e",
        "B|.",
    ],
    // case 105 (width=1)
    &[
        "H|O", "H|v", "H|e", "H|r", "H|v", "H|i", "H|e", "H|w", "B|T", "B|h", "B|e", "B|t", "B|e",
        "B|a", "B|m", "B|r", "B|e", "B|v", "B|i", "B|e", "B|w", "B|e", "B|d", "B|t", "B|h", "B|e",
        "B|v", "B|0", "B|.", "B|5", "B|r", "B|e", "B|l", "B|e", "B|a", "B|s", "B|e", "B|c", "B|h",
        "B|e", "B|c", "B|k", "B|l", "B|i", "B|s", "B|t", "B|a", "B|n", "B|d", "B|a", "B|g", "B|r",
        "B|e", "B|e", "B|d", "B|o", "B|n", "B|a", "B|t", "B|w", "B|o", "B|-", "B|d", "B|a", "B|y",
        "B|b", "B|u", "B|f", "B|f", "B|e", "B|r", "B|f", "B|o", "B|r", "B|f", "B|i", "B|n", "B|a",
        "B|l", "B|Q", "B|A", "B|.", "", "H|D", "H|e", "H|c", "H|i", "H|s", "H|i", "H|o", "H|n",
        "H|s", "B|- M", "B|o", "B|v", "B|e", "B|t", "B|h", "B|e", "B|r", "B|e", "B|l", "B|e",
        "B|a", "B|s", "B|e", "B|d", "B|e", "B|p", "B|l", "B|o", "B|y", "B|m", "B|e", "B|n", "B|t",
        "B|t", "B|o", "B|T", "B|h", "B|u", "B|r", "B|s", "B|d", "B|a", "B|y", "B|a", "B|t", "B|1",
        "B|5", "B|:", "B|0", "B|0", "B|U", "B|T", "B|C", "B|.", "B|- K", "B|e", "B|e", "B|p",
        "B|s", "B|t", "B|a", "B|g", "B|i", "B|n", "B|g", "B|i", "B|n", "B|f", "B|r", "B|a", "B|s",
        "B|t", "B|r", "B|u", "B|c", "B|t", "B|u", "B|r", "B|e", "B|s", "B|p", "B|e", "B|n", "B|d",
        "B|u", "B|n", "B|d", "B|e", "B|r", "B|$", "B|4", "B|5", "B|0", "B|p", "B|e", "B|r", "B|m",
        "B|o", "B|n", "B|t", "B|h", "B|.", "", "H|A", "H|c", "H|t", "H|i", "H|o", "H|n", "H|i",
        "H|t", "H|e", "H|m", "H|s", "B|- A", "B|l", "B|e", "B|x", "B|:", "B|P", "B|u", "B|b",
        "B|l", "B|i", "B|s", "B|h", "B|t", "B|h", "B|e", "B|m", "B|i", "B|g", "B|r", "B|a", "B|t",
        "B|i", "B|o", "B|n", "B|c", "B|h", "B|e", "B|c", "B|k", "B|l", "B|i", "B|s", "B|t", "B|b",
        "B|e", "B|f", "B|o", "B|r", "B|e", "B|1", "B|7", "B|:", "B|0", "B|0", "B|U", "B|T", "B|C",
        "B|.", "B|- S", "B|a", "B|m", "B|:", "B|V", "B|e", "B|r", "B|i", "B|f", "B|y", "B|b",
        "B|a", "B|c", "B|k", "B|u", "B|p", "B|r", "B|e", "B|s", "B|t", "B|o", "B|r", "B|e", "B|l",
        "B|a", "B|t", "B|e", "B|n", "B|c", "B|y", "B|o", "B|n", "B|t", "B|h", "B|e", "B|s", "B|t",
        "B|a", "B|g", "B|i", "B|n", "B|g", "B|d", "B|a", "B|t", "B|a", "B|b", "B|a", "B|s", "B|e",
        "B|.",
    ],
    // case 106 (width=5)
    &[
        "H|Overv",
        "H|iew",
        "B|The",
        "B|team",
        "B|revie",
        "B|wed",
        "B|the",
        "B|v0.5",
        "B|relea",
        "B|se",
        "B|check",
        "B|list",
        "B|and",
        "B|agree",
        "B|d on",
        "B|a",
        "B|two-d",
        "B|ay",
        "B|buffe",
        "B|r for",
        "B|final",
        "B|QA.",
        "",
        "H|Decis",
        "H|ions",
        "B|- Move",
        "B|the",
        "B|relea",
        "B|se",
        "B|deplo",
        "B|yment",
        "B|to",
        "B|Thurs",
        "B|day",
        "B|at",
        "B|15:00",
        "B|UTC.",
        "B|- Keep",
        "B|stagi",
        "B|ng",
        "B|infra",
        "B|struc",
        "B|ture",
        "B|spend",
        "B|under",
        "B|$450",
        "B|per",
        "B|month",
        "B|.",
        "",
        "H|Actio",
        "H|n",
        "H|items",
        "B|- Alex:",
        "B|Publi",
        "B|sh",
        "B|the",
        "B|migra",
        "B|tion",
        "B|check",
        "B|list",
        "B|befor",
        "B|e",
        "B|17:00",
        "B|UTC.",
        "B|- Sam:",
        "B|Verif",
        "B|y",
        "B|backu",
        "B|p",
        "B|resto",
        "B|re",
        "B|laten",
        "B|cy on",
        "B|the",
        "B|stagi",
        "B|ng",
        "B|datab",
        "B|ase.",
    ],
    // case 107 (width=6)
    &[
        "H|Overvi",
        "H|ew",
        "B|The",
        "B|team",
        "B|review",
        "B|ed the",
        "B|v0.5",
        "B|releas",
        "B|e",
        "B|checkl",
        "B|ist",
        "B|and",
        "B|agreed",
        "B|on a",
        "B|two-da",
        "B|y",
        "B|buffer",
        "B|for",
        "B|final",
        "B|QA.",
        "",
        "H|Decisi",
        "H|ons",
        "B|- Move",
        "B|the",
        "B|releas",
        "B|e",
        "B|deploy",
        "B|ment",
        "B|to",
        "B|Thursd",
        "B|ay at",
        "B|15:00",
        "B|UTC.",
        "B|- Keep",
        "B|stagin",
        "B|g",
        "B|infras",
        "B|tructu",
        "B|re",
        "B|spend",
        "B|under",
        "B|$450",
        "B|per",
        "B|month.",
        "",
        "H|Action",
        "H|items",
        "B|- Alex:",
        "B|Publis",
        "B|h the",
        "B|migrat",
        "B|ion",
        "B|checkl",
        "B|ist",
        "B|before",
        "B|17:00",
        "B|UTC.",
        "B|- Sam:",
        "B|Verify",
        "B|backup",
        "B|restor",
        "B|e",
        "B|latenc",
        "B|y on",
        "B|the",
        "B|stagin",
        "B|g",
        "B|databa",
        "B|se.",
    ],
    // case 108 (width=7)
    &[
        "H|Overvie",
        "H|w",
        "B|The",
        "B|team",
        "B|reviewe",
        "B|d the",
        "B|v0.5",
        "B|release",
        "B|checkli",
        "B|st and",
        "B|agreed",
        "B|on a",
        "B|two-day",
        "B|buffer",
        "B|for",
        "B|final",
        "B|QA.",
        "",
        "H|Decisio",
        "H|ns",
        "B|- Move",
        "B|  the",
        "B|  relea",
        "B|  se",
        "B|  deplo",
        "B|  yment",
        "B|  to",
        "B|  Thurs",
        "B|  day",
        "B|  at",
        "B|  15:00",
        "B|  UTC.",
        "B|- Keep",
        "B|  stagi",
        "B|  ng",
        "B|  infra",
        "B|  struc",
        "B|  ture",
        "B|  spend",
        "B|  under",
        "B|  $450",
        "B|  per",
        "B|  month",
        "B|  .",
        "",
        "H|Action",
        "H|items",
        "B|- Alex:",
        "B|  Publi",
        "B|  sh",
        "B|  the",
        "B|  migra",
        "B|  tion",
        "B|  check",
        "B|  list",
        "B|  befor",
        "B|  e",
        "B|  17:00",
        "B|  UTC.",
        "B|- Sam:",
        "B|  Verif",
        "B|  y",
        "B|  backu",
        "B|  p",
        "B|  resto",
        "B|  re",
        "B|  laten",
        "B|  cy on",
        "B|  the",
        "B|  stagi",
        "B|  ng",
        "B|  datab",
        "B|  ase.",
    ],
    // case 109 (width=20)
    &[
        "H|Overview",
        "B|The team reviewed",
        "B|the v0.5 release",
        "B|checklist and agreed",
        "B|on a two-day buffer",
        "B|for final QA.",
        "",
        "H|Decisions",
        "B|- Move the release",
        "B|  deployment to",
        "B|  Thursday at 15:00",
        "B|  UTC.",
        "B|- Keep staging",
        "B|  infrastructure",
        "B|  spend under $450",
        "B|  per month.",
        "",
        "H|Action items",
        "B|- Alex: Publish the",
        "B|  migration",
        "B|  checklist before",
        "B|  17:00 UTC.",
        "B|- Sam: Verify backup",
        "B|  restore latency on",
        "B|  the staging",
        "B|  database.",
    ],
    // case 110 (width=40)
    &[
        "H|Overview",
        "B|The team reviewed the v0.5 release",
        "B|checklist and agreed on a two-day buffer",
        "B|for final QA.",
        "",
        "H|Decisions",
        "B|- Move the release deployment to",
        "B|  Thursday at 15:00 UTC.",
        "B|- Keep staging infrastructure spend",
        "B|  under $450 per month.",
        "",
        "H|Action items",
        "B|- Alex: Publish the migration checklist",
        "B|  before 17:00 UTC.",
        "B|- Sam: Verify backup restore latency on",
        "B|  the staging database.",
    ],
    // case 111 (width=80)
    &[
        "H|Overview",
        "B|The team reviewed the v0.5 release checklist and agreed on a two-day buffer for",
        "B|final QA.",
        "",
        "H|Decisions",
        "B|- Move the release deployment to Thursday at 15:00 UTC.",
        "B|- Keep staging infrastructure spend under $450 per month.",
        "",
        "H|Action items",
        "B|- Alex: Publish the migration checklist before 17:00 UTC.",
        "B|- Sam: Verify backup restore latency on the staging database.",
    ],
];

const EXPECTED_SELECTABLE: &[&[&str]] = &[
    // case 0 (width=0)
    &[],
    // case 1 (width=1)
    &[],
    // case 2 (width=5)
    &[],
    // case 3 (width=6)
    &[],
    // case 4 (width=7)
    &[],
    // case 5 (width=20)
    &[],
    // case 6 (width=40)
    &[],
    // case 7 (width=80)
    &[],
    // case 8 (width=0)
    &[],
    // case 9 (width=1)
    &[],
    // case 10 (width=5)
    &[],
    // case 11 (width=6)
    &[],
    // case 12 (width=7)
    &[],
    // case 13 (width=20)
    &[],
    // case 14 (width=40)
    &[],
    // case 15 (width=80)
    &[],
    // case 16 (width=0)
    &[],
    // case 17 (width=1)
    &[
        "0|00|H", "0|10|1", "0|00|H", "0|10|2", "0|00|H", "0|10|3", "0|00|H", "0|10|4", "0|00|H",
        "0|10|5", "0|00|H", "0|10|6",
    ],
    // case 18 (width=5)
    &[
        "0|00|H1", "0|00|H2", "0|00|H3", "0|00|H4", "0|00|H5", "0|00|H6",
    ],
    // case 19 (width=6)
    &[
        "0|00|H1", "0|00|H2", "0|00|H3", "0|00|H4", "0|00|H5", "0|00|H6",
    ],
    // case 20 (width=7)
    &[
        "0|00|H1", "0|00|H2", "0|00|H3", "0|00|H4", "0|00|H5", "0|00|H6",
    ],
    // case 21 (width=20)
    &[
        "0|00|H1", "0|00|H2", "0|00|H3", "0|00|H4", "0|00|H5", "0|00|H6",
    ],
    // case 22 (width=40)
    &[
        "0|00|H1", "0|00|H2", "0|00|H3", "0|00|H4", "0|00|H5", "0|00|H6",
    ],
    // case 23 (width=80)
    &[
        "0|00|H1", "0|00|H2", "0|00|H3", "0|00|H4", "0|00|H5", "0|00|H6",
    ],
    // case 24 (width=0)
    &[],
    // case 25 (width=1)
    &[
        "0|00|#", "0|10|#", "0|10|#", "0|10|#", "0|10|#", "0|10|#", "0|10|#", "0|11|s", "0|10|e",
        "0|10|v", "0|10|e", "0|10|n", "0|00|#", "0|10|n", "0|10|o", "0|10|s", "0|10|p", "0|10|a",
        "0|10|c", "0|10|e", "0|00|T", "0|10|a", "0|10|b", "0|10|b", "0|10|e", "0|10|d", "0|11|h",
        "0|10|e", "0|10|a", "0|10|d", "0|10|i", "0|10|n", "0|10|g",
    ],
    // case 26 (width=5)
    &[
        "0|00|#####",
        "0|10|##",
        "0|11|seven",
        "0|00|#nosp",
        "0|10|ace",
        "0|00|Tabbe",
        "0|10|d",
        "0|11|headi",
        "0|10|ng",
    ],
    // case 27 (width=6)
    &[
        "0|00|######",
        "0|10|#",
        "0|11|seven",
        "0|00|#nospa",
        "0|10|ce",
        "0|00|Tabbed",
        "0|11|headin",
        "0|10|g",
    ],
    // case 28 (width=7)
    &[
        "0|00|#######",
        "0|11|seven",
        "0|00|#nospac",
        "0|10|e",
        "0|00|Tabbed",
        "0|11|heading",
    ],
    // case 29 (width=20)
    &["0|00|####### seven", "0|00|#nospace", "0|00|Tabbed heading"],
    // case 30 (width=40)
    &["0|00|####### seven", "0|00|#nospace", "0|00|Tabbed heading"],
    // case 31 (width=80)
    &["0|00|####### seven", "0|00|#nospace", "0|00|Tabbed heading"],
    // case 32 (width=0)
    &[],
    // case 33 (width=1)
    &[
        "0|00|B", "0|10|e", "0|10|f", "0|10|o", "0|10|r", "0|10|e", "0|00|", "0|00|A", "0|10|f",
        "0|10|t", "0|10|e", "0|10|r",
    ],
    // case 34 (width=5)
    &["0|00|Befor", "0|10|e", "0|00|", "0|00|After"],
    // case 35 (width=6)
    &["0|00|Before", "0|00|", "0|00|After"],
    // case 36 (width=7)
    &["0|00|Before", "0|00|", "0|00|After"],
    // case 37 (width=20)
    &["0|00|Before", "0|00|", "0|00|After"],
    // case 38 (width=40)
    &["0|00|Before", "0|00|", "0|00|After"],
    // case 39 (width=80)
    &["0|00|Before", "0|00|", "0|00|After"],
    // case 40 (width=0)
    &[
        "0|00|- F", "0|10|i", "0|10|r", "0|10|s", "0|10|t", "0|11|h", "0|10|y", "0|10|p", "0|10|h",
        "0|10|e", "0|10|n", "0|11|b", "0|10|u", "0|10|l", "0|10|l", "0|10|e", "0|10|t", "0|11|i",
        "0|10|t", "0|10|e", "0|10|m", "0|11|t", "0|10|h", "0|10|a", "0|10|t", "0|11|w", "0|10|r",
        "0|10|a", "0|10|p", "0|10|s", "0|11|a", "0|10|c", "0|10|r", "0|10|o", "0|10|s", "0|10|s",
        "0|11|m", "0|10|u", "0|10|l", "0|10|t", "0|10|i", "0|10|p", "0|10|l", "0|10|e", "0|11|l",
        "0|10|i", "0|10|n", "0|10|e", "0|10|s",
    ],
    // case 41 (width=1)
    &[
        "0|00|- F", "0|10|i", "0|10|r", "0|10|s", "0|10|t", "0|11|h", "0|10|y", "0|10|p", "0|10|h",
        "0|10|e", "0|10|n", "0|11|b", "0|10|u", "0|10|l", "0|10|l", "0|10|e", "0|10|t", "0|11|i",
        "0|10|t", "0|10|e", "0|10|m", "0|11|t", "0|10|h", "0|10|a", "0|10|t", "0|11|w", "0|10|r",
        "0|10|a", "0|10|p", "0|10|s", "0|11|a", "0|10|c", "0|10|r", "0|10|o", "0|10|s", "0|10|s",
        "0|11|m", "0|10|u", "0|10|l", "0|10|t", "0|10|i", "0|10|p", "0|10|l", "0|10|e", "0|11|l",
        "0|10|i", "0|10|n", "0|10|e", "0|10|s",
    ],
    // case 42 (width=5)
    &[
        "0|00|- First",
        "0|11|hyphe",
        "0|10|n",
        "0|11|bulle",
        "0|10|t",
        "0|11|item",
        "0|11|that",
        "0|11|wraps",
        "0|11|acros",
        "0|10|s",
        "0|11|multi",
        "0|10|ple",
        "0|11|lines",
    ],
    // case 43 (width=6)
    &[
        "0|00|- First",
        "0|11|hyphen",
        "0|11|bullet",
        "0|11|item",
        "0|11|that",
        "0|11|wraps",
        "0|11|across",
        "0|11|multip",
        "0|10|le",
        "0|11|lines",
    ],
    // case 44 (width=7)
    &[
        "0|00|- First",
        "2|11|hyphe",
        "2|10|n",
        "2|11|bulle",
        "2|10|t",
        "2|11|item",
        "2|11|that",
        "2|11|wraps",
        "2|11|acros",
        "2|10|s",
        "2|11|multi",
        "2|10|ple",
        "2|11|lines",
    ],
    // case 45 (width=20)
    &[
        "0|00|- First hyphen",
        "2|11|bullet item that",
        "2|11|wraps across",
        "2|11|multiple lines",
    ],
    // case 46 (width=40)
    &[
        "0|00|- First hyphen bullet item that wraps",
        "2|11|across multiple lines",
    ],
    // case 47 (width=80)
    &["0|00|- First hyphen bullet item that wraps across multiple lines"],
    // case 48 (width=0)
    &[
        "0|00|* S", "0|10|e", "0|10|c", "0|10|o", "0|10|n", "0|10|d", "0|11|a", "0|10|s", "0|10|t",
        "0|10|e", "0|10|r", "0|10|i", "0|10|s", "0|10|k", "0|11|b", "0|10|u", "0|10|l", "0|10|l",
        "0|10|e", "0|10|t", "0|11|i", "0|10|t", "0|10|e", "0|10|m", "0|11|t", "0|10|h", "0|10|a",
        "0|10|t", "0|11|w", "0|10|r", "0|10|a", "0|10|p", "0|10|s", "0|11|a", "0|10|c", "0|10|r",
        "0|10|o", "0|10|s", "0|10|s", "0|11|m", "0|10|u", "0|10|l", "0|10|t", "0|10|i", "0|10|p",
        "0|10|l", "0|10|e", "0|11|l", "0|10|i", "0|10|n", "0|10|e", "0|10|s",
    ],
    // case 49 (width=1)
    &[
        "0|00|* S", "0|10|e", "0|10|c", "0|10|o", "0|10|n", "0|10|d", "0|11|a", "0|10|s", "0|10|t",
        "0|10|e", "0|10|r", "0|10|i", "0|10|s", "0|10|k", "0|11|b", "0|10|u", "0|10|l", "0|10|l",
        "0|10|e", "0|10|t", "0|11|i", "0|10|t", "0|10|e", "0|10|m", "0|11|t", "0|10|h", "0|10|a",
        "0|10|t", "0|11|w", "0|10|r", "0|10|a", "0|10|p", "0|10|s", "0|11|a", "0|10|c", "0|10|r",
        "0|10|o", "0|10|s", "0|10|s", "0|11|m", "0|10|u", "0|10|l", "0|10|t", "0|10|i", "0|10|p",
        "0|10|l", "0|10|e", "0|11|l", "0|10|i", "0|10|n", "0|10|e", "0|10|s",
    ],
    // case 50 (width=5)
    &[
        "0|00|* Secon",
        "0|10|d",
        "0|11|aster",
        "0|10|isk",
        "0|11|bulle",
        "0|10|t",
        "0|11|item",
        "0|11|that",
        "0|11|wraps",
        "0|11|acros",
        "0|10|s",
        "0|11|multi",
        "0|10|ple",
        "0|11|lines",
    ],
    // case 51 (width=6)
    &[
        "0|00|* Second",
        "0|11|asteri",
        "0|10|sk",
        "0|11|bullet",
        "0|11|item",
        "0|11|that",
        "0|11|wraps",
        "0|11|across",
        "0|11|multip",
        "0|10|le",
        "0|11|lines",
    ],
    // case 52 (width=7)
    &[
        "0|00|* Secon",
        "2|10|d",
        "2|11|aster",
        "2|10|isk",
        "2|11|bulle",
        "2|10|t",
        "2|11|item",
        "2|11|that",
        "2|11|wraps",
        "2|11|acros",
        "2|10|s",
        "2|11|multi",
        "2|10|ple",
        "2|11|lines",
    ],
    // case 53 (width=20)
    &[
        "0|00|* Second asterisk",
        "2|11|bullet item that",
        "2|11|wraps across",
        "2|11|multiple lines",
    ],
    // case 54 (width=40)
    &[
        "0|00|* Second asterisk bullet item that wraps",
        "2|11|across multiple lines",
    ],
    // case 55 (width=80)
    &["0|00|* Second asterisk bullet item that wraps across multiple lines"],
    // case 56 (width=0)
    &[
        "0|00|• T",
        "0|10|h",
        "0|10|i",
        "0|10|r",
        "0|10|d",
        "0|11|u",
        "0|10|n",
        "0|10|i",
        "0|10|c",
        "0|10|o",
        "0|10|d",
        "0|10|e",
        "0|11|b",
        "0|10|u",
        "0|10|l",
        "0|10|l",
        "0|10|e",
        "0|10|t",
        "0|11|i",
        "0|10|t",
        "0|10|e",
        "0|10|m",
        "0|11|t",
        "0|10|h",
        "0|10|a",
        "0|10|t",
        "0|11|w",
        "0|10|r",
        "0|10|a",
        "0|10|p",
        "0|10|s",
        "0|11|a",
        "0|10|c",
        "0|10|r",
        "0|10|o",
        "0|10|s",
        "0|10|s",
        "0|11|m",
        "0|10|u",
        "0|10|l",
        "0|10|t",
        "0|10|i",
        "0|10|p",
        "0|10|l",
        "0|10|e",
        "0|11|l",
        "0|10|i",
        "0|10|n",
        "0|10|e",
        "0|10|s",
    ],
    // case 57 (width=1)
    &[
        "0|00|• T",
        "0|10|h",
        "0|10|i",
        "0|10|r",
        "0|10|d",
        "0|11|u",
        "0|10|n",
        "0|10|i",
        "0|10|c",
        "0|10|o",
        "0|10|d",
        "0|10|e",
        "0|11|b",
        "0|10|u",
        "0|10|l",
        "0|10|l",
        "0|10|e",
        "0|10|t",
        "0|11|i",
        "0|10|t",
        "0|10|e",
        "0|10|m",
        "0|11|t",
        "0|10|h",
        "0|10|a",
        "0|10|t",
        "0|11|w",
        "0|10|r",
        "0|10|a",
        "0|10|p",
        "0|10|s",
        "0|11|a",
        "0|10|c",
        "0|10|r",
        "0|10|o",
        "0|10|s",
        "0|10|s",
        "0|11|m",
        "0|10|u",
        "0|10|l",
        "0|10|t",
        "0|10|i",
        "0|10|p",
        "0|10|l",
        "0|10|e",
        "0|11|l",
        "0|10|i",
        "0|10|n",
        "0|10|e",
        "0|10|s",
    ],
    // case 58 (width=5)
    &[
        "0|00|• Third",
        "0|11|unico",
        "0|10|de",
        "0|11|bulle",
        "0|10|t",
        "0|11|item",
        "0|11|that",
        "0|11|wraps",
        "0|11|acros",
        "0|10|s",
        "0|11|multi",
        "0|10|ple",
        "0|11|lines",
    ],
    // case 59 (width=6)
    &[
        "0|00|• Third",
        "0|11|unicod",
        "0|10|e",
        "0|11|bullet",
        "0|11|item",
        "0|11|that",
        "0|11|wraps",
        "0|11|across",
        "0|11|multip",
        "0|10|le",
        "0|11|lines",
    ],
    // case 60 (width=7)
    &[
        "0|00|• Third",
        "2|11|unico",
        "2|10|de",
        "2|11|bulle",
        "2|10|t",
        "2|11|item",
        "2|11|that",
        "2|11|wraps",
        "2|11|acros",
        "2|10|s",
        "2|11|multi",
        "2|10|ple",
        "2|11|lines",
    ],
    // case 61 (width=20)
    &[
        "0|00|• Third unicode",
        "2|11|bullet item that",
        "2|11|wraps across",
        "2|11|multiple lines",
    ],
    // case 62 (width=40)
    &[
        "0|00|• Third unicode bullet item that wraps",
        "2|11|across multiple lines",
    ],
    // case 63 (width=80)
    &["0|00|• Third unicode bullet item that wraps across multiple lines"],
    // case 64 (width=0)
    &[
        "0|00|- e", "0|10|x", "0|10|t", "0|10|r", "0|10|a", "0|11|s", "0|10|p", "0|10|a", "0|10|c",
        "0|10|e", "0|10|s", "0|11|a", "0|10|f", "0|10|t", "0|10|e", "0|10|r", "0|11|m", "0|10|a",
        "0|10|r", "0|10|k", "0|10|e", "0|10|r",
    ],
    // case 65 (width=1)
    &[
        "0|00|-", "0|00|-", "0|00|- e", "0|10|x", "0|10|t", "0|10|r", "0|10|a", "0|11|s", "0|10|p",
        "0|10|a", "0|10|c", "0|10|e", "0|10|s", "0|11|a", "0|10|f", "0|10|t", "0|10|e", "0|10|r",
        "0|11|m", "0|10|a", "0|10|r", "0|10|k", "0|10|e", "0|10|r",
    ],
    // case 66 (width=5)
    &[
        "0|00|-",
        "0|00|-",
        "0|00|- extra",
        "0|11|space",
        "0|10|s",
        "0|11|after",
        "0|11|marke",
        "0|10|r",
    ],
    // case 67 (width=6)
    &[
        "0|00|-",
        "0|00|-",
        "0|00|- extra",
        "0|11|spaces",
        "0|11|after",
        "0|11|marker",
    ],
    // case 68 (width=7)
    &[
        "0|00|-",
        "0|00|-",
        "0|00|- extra",
        "2|11|space",
        "2|10|s",
        "2|11|after",
        "2|11|marke",
        "2|10|r",
    ],
    // case 69 (width=20)
    &[
        "0|00|-",
        "0|00|-",
        "0|00|- extra spaces after",
        "2|11|marker",
    ],
    // case 70 (width=40)
    &["0|00|-", "0|00|-", "0|00|- extra spaces after marker"],
    // case 71 (width=80)
    &["0|00|-", "0|00|-", "0|00|- extra spaces after marker"],
    // case 72 (width=0)
    &[],
    // case 73 (width=1)
    &[
        "0|00|공", "0|10|백", "0|10|없", "0|10|이", "0|10|길", "0|10|게", "0|10|이", "0|10|어",
        "0|10|지", "0|10|는", "0|10|한", "0|10|국", "0|10|어", "0|10|요", "0|10|약", "0|10|문",
        "0|10|장", "0|10|줄", "0|10|바", "0|10|꿈", "0|10|테", "0|10|스", "0|10|트",
    ],
    // case 74 (width=5)
    &[
        "0|00|공백",
        "0|10|없이",
        "0|10|길게",
        "0|10|이어",
        "0|10|지는",
        "0|10|한국",
        "0|10|어요",
        "0|10|약문",
        "0|10|장줄",
        "0|10|바꿈",
        "0|10|테스",
        "0|10|트",
    ],
    // case 75 (width=6)
    &[
        "0|00|공백없",
        "0|10|이길게",
        "0|10|이어지",
        "0|10|는한국",
        "0|10|어요약",
        "0|10|문장줄",
        "0|10|바꿈테",
        "0|10|스트",
    ],
    // case 76 (width=7)
    &[
        "0|00|공백없",
        "0|10|이길게",
        "0|10|이어지",
        "0|10|는한국",
        "0|10|어요약",
        "0|10|문장줄",
        "0|10|바꿈테",
        "0|10|스트",
    ],
    // case 77 (width=20)
    &[
        "0|00|공백없이길게이어지는",
        "0|10|한국어요약문장줄바꿈",
        "0|10|테스트",
    ],
    // case 78 (width=40)
    &[
        "0|00|공백없이길게이어지는한국어요약문장줄바꿈",
        "0|10|테스트",
    ],
    // case 79 (width=80)
    &["0|00|공백없이길게이어지는한국어요약문장줄바꿈테스트"],
    // case 80 (width=0)
    &[
        "0|00|- 핵",
        "0|10|심",
        "0|11|결",
        "0|10|정",
        "0|11|사",
        "0|10|항",
        "0|10|을",
        "0|11|한",
        "0|10|국",
        "0|10|어",
        "0|11|글",
        "0|10|머",
        "0|10|리",
        "0|10|표",
        "0|10|로",
        "0|11|정",
        "0|10|리",
    ],
    // case 81 (width=1)
    &[
        "0|00|회",
        "0|10|의",
        "0|11|요",
        "0|10|약",
        "0|11|결",
        "0|10|과",
        "0|10|를",
        "0|11|화",
        "0|10|면",
        "0|10|과",
        "0|11|선",
        "0|10|택",
        "0|11|복",
        "0|10|사",
        "0|10|에",
        "0|10|서",
        "0|11|같",
        "0|10|은",
        "0|11|줄",
        "0|10|로",
        "0|11|맞",
        "0|10|춘",
        "0|10|다",
        "0|00|- 핵",
        "0|10|심",
        "0|11|결",
        "0|10|정",
        "0|11|사",
        "0|10|항",
        "0|10|을",
        "0|11|한",
        "0|10|국",
        "0|10|어",
        "0|11|글",
        "0|10|머",
        "0|10|리",
        "0|10|표",
        "0|10|로",
        "0|11|정",
        "0|10|리",
    ],
    // case 82 (width=5)
    &[
        "0|00|회의",
        "0|11|요약",
        "0|11|결과",
        "0|10|를",
        "0|11|화면",
        "0|10|과",
        "0|11|선택",
        "0|11|복사",
        "0|10|에서",
        "0|11|같은",
        "0|11|줄로",
        "0|11|맞춘",
        "0|10|다",
        "0|00|- 핵심",
        "0|11|결정",
        "0|11|사항",
        "0|10|을",
        "0|11|한국",
        "0|10|어",
        "0|11|글머",
        "0|10|리표",
        "0|10|로",
        "0|11|정리",
    ],
    // case 83 (width=6)
    &[
        "0|00|회의",
        "0|11|요약",
        "0|11|결과를",
        "0|11|화면과",
        "0|11|선택",
        "0|11|복사에",
        "0|10|서",
        "0|11|같은",
        "0|11|줄로",
        "0|11|맞춘다",
        "0|00|- 핵심",
        "0|11|결정",
        "0|11|사항을",
        "0|11|한국어",
        "0|11|글머리",
        "0|10|표로",
        "0|11|정리",
    ],
    // case 84 (width=7)
    &[
        "0|00|회의",
        "0|11|요약",
        "0|11|결과를",
        "0|11|화면과",
        "0|11|선택",
        "0|11|복사에",
        "0|10|서 같은",
        "0|11|줄로",
        "0|11|맞춘다",
        "0|00|- 핵심",
        "2|11|결정",
        "2|11|사항",
        "2|10|을",
        "2|11|한국",
        "2|10|어",
        "2|11|글머",
        "2|10|리표",
        "2|10|로",
        "2|11|정리",
    ],
    // case 85 (width=20)
    &[
        "0|00|회의 요약 결과를",
        "0|11|화면과 선택 복사에서",
        "0|11|같은 줄로 맞춘다",
        "0|00|- 핵심 결정 사항을",
        "2|11|한국어 글머리표로",
        "2|11|정리",
    ],
    // case 86 (width=40)
    &[
        "0|00|회의 요약 결과를 화면과 선택 복사에서",
        "0|11|같은 줄로 맞춘다",
        "0|00|- 핵심 결정 사항을 한국어 글머리표로",
        "2|11|정리",
    ],
    // case 87 (width=80)
    &[
        "0|00|회의 요약 결과를 화면과 선택 복사에서 같은 줄로 맞춘다",
        "0|00|- 핵심 결정 사항을 한국어 글머리표로 정리",
    ],
    // case 88 (width=0)
    &[
        "0|00|- i", "0|10|n", "0|10|d", "0|10|e", "0|10|n", "0|10|t", "0|10|e", "0|10|d", "0|11|b",
        "0|10|u", "0|10|l", "0|10|l", "0|10|e", "0|10|t", "0|11|w", "0|10|r", "0|10|a", "0|10|p",
        "0|10|s", "0|11|n", "0|10|i", "0|10|c", "0|10|e", "0|10|l", "0|10|y",
    ],
    // case 89 (width=1)
    &[
        "0|00|F", "0|10|i", "0|10|r", "0|10|s", "0|10|t", "0|11|l", "0|10|i", "0|10|n", "0|10|e",
        "0|00|", "0|00|S", "0|10|e", "0|10|c", "0|10|o", "0|10|n", "0|10|d", "0|11|l", "0|10|i",
        "0|10|n", "0|10|e", "0|00|", "0|00|- i", "0|10|n", "0|10|d", "0|10|e", "0|10|n", "0|10|t",
        "0|10|e", "0|10|d", "0|11|b", "0|10|u", "0|10|l", "0|10|l", "0|10|e", "0|10|t", "0|11|w",
        "0|10|r", "0|10|a", "0|10|p", "0|10|s", "0|11|n", "0|10|i", "0|10|c", "0|10|e", "0|10|l",
        "0|10|y",
    ],
    // case 90 (width=5)
    &[
        "0|00|First",
        "0|11|line",
        "0|00|",
        "0|00|Secon",
        "0|10|d",
        "0|11|line",
        "0|00|",
        "0|00|- inden",
        "0|10|ted",
        "0|11|bulle",
        "0|10|t",
        "0|11|wraps",
        "0|11|nicel",
        "0|10|y",
    ],
    // case 91 (width=6)
    &[
        "0|00|First",
        "0|11|line",
        "0|00|",
        "0|00|Second",
        "0|11|line",
        "0|00|",
        "0|00|- indent",
        "0|10|ed",
        "0|11|bullet",
        "0|11|wraps",
        "0|11|nicely",
    ],
    // case 92 (width=7)
    &[
        "0|00|First",
        "0|11|line",
        "0|00|",
        "0|00|Second",
        "0|11|line",
        "0|00|",
        "0|00|- inden",
        "2|10|ted",
        "2|11|bulle",
        "2|10|t",
        "2|11|wraps",
        "2|11|nicel",
        "2|10|y",
    ],
    // case 93 (width=20)
    &[
        "0|00|First line",
        "0|00|",
        "0|00|Second line",
        "0|00|",
        "0|00|- indented bullet",
        "2|11|wraps nicely",
    ],
    // case 94 (width=40)
    &[
        "0|00|First line",
        "0|00|",
        "0|00|Second line",
        "0|00|",
        "0|00|- indented bullet wraps nicely",
    ],
    // case 95 (width=80)
    &[
        "0|00|First line",
        "0|00|",
        "0|00|Second line",
        "0|00|",
        "0|00|- indented bullet wraps nicely",
    ],
    // case 96 (width=0)
    &[
        "0|00|- B", "0|10|u", "0|10|l", "0|10|l", "0|10|e", "0|10|t", "0|11|a", "0|10|f", "0|10|t",
        "0|10|e", "0|10|r", "0|11|C", "0|10|R", "0|10|L", "0|10|F", "0|11|b", "0|10|l", "0|10|a",
        "0|10|n", "0|10|k",
    ],
    // case 97 (width=1)
    &[
        "0|00|C", "0|10|R", "0|10|L", "0|10|F", "0|11|H", "0|10|e", "0|10|a", "0|10|d", "0|10|i",
        "0|10|n", "0|10|g", "0|00|1", "0|10|.", "0|11|F", "0|10|i", "0|10|r", "0|10|s", "0|10|t",
        "0|11|n", "0|10|u", "0|10|m", "0|10|b", "0|10|e", "0|10|r", "0|10|e", "0|10|d", "0|11|i",
        "0|10|t", "0|10|e", "0|10|m", "0|00|", "0|00|- B", "0|10|u", "0|10|l", "0|10|l", "0|10|e",
        "0|10|t", "0|11|a", "0|10|f", "0|10|t", "0|10|e", "0|10|r", "0|11|C", "0|10|R", "0|10|L",
        "0|10|F", "0|11|b", "0|10|l", "0|10|a", "0|10|n", "0|10|k",
    ],
    // case 98 (width=5)
    &[
        "0|00|CRLF",
        "0|11|Headi",
        "0|10|ng",
        "0|00|1.",
        "0|11|First",
        "0|11|numbe",
        "0|10|red",
        "0|11|item",
        "0|00|",
        "0|00|- Bulle",
        "0|10|t",
        "0|11|after",
        "0|11|CRLF",
        "0|11|blank",
    ],
    // case 99 (width=6)
    &[
        "0|00|CRLF",
        "0|11|Headin",
        "0|10|g",
        "0|00|1.",
        "0|11|First",
        "0|11|number",
        "0|10|ed",
        "0|11|item",
        "0|00|",
        "0|00|- Bullet",
        "0|11|after",
        "0|11|CRLF",
        "0|11|blank",
    ],
    // case 100 (width=7)
    &[
        "0|00|CRLF",
        "0|11|Heading",
        "0|00|1.",
        "0|11|First",
        "0|11|numbere",
        "0|10|d item",
        "0|00|",
        "0|00|- Bulle",
        "2|10|t",
        "2|11|after",
        "2|11|CRLF",
        "2|11|blank",
    ],
    // case 101 (width=20)
    &[
        "0|00|CRLF Heading",
        "0|00|1. First numbered",
        "0|11|item",
        "0|00|",
        "0|00|- Bullet after CRLF",
        "2|11|blank",
    ],
    // case 102 (width=40)
    &[
        "0|00|CRLF Heading",
        "0|00|1. First numbered item",
        "0|00|",
        "0|00|- Bullet after CRLF blank",
    ],
    // case 103 (width=80)
    &[
        "0|00|CRLF Heading",
        "0|00|1. First numbered item",
        "0|00|",
        "0|00|- Bullet after CRLF blank",
    ],
    // case 104 (width=0)
    &[
        "0|00|- M", "0|10|o", "0|10|v", "0|10|e", "0|11|t", "0|10|h", "0|10|e", "0|11|r", "0|10|e",
        "0|10|l", "0|10|e", "0|10|a", "0|10|s", "0|10|e", "0|11|d", "0|10|e", "0|10|p", "0|10|l",
        "0|10|o", "0|10|y", "0|10|m", "0|10|e", "0|10|n", "0|10|t", "0|11|t", "0|10|o", "0|11|T",
        "0|10|h", "0|10|u", "0|10|r", "0|10|s", "0|10|d", "0|10|a", "0|10|y", "0|11|a", "0|10|t",
        "0|11|1", "0|10|5", "0|10|:", "0|10|0", "0|10|0", "0|11|U", "0|10|T", "0|10|C", "0|10|.",
        "0|00|- K", "0|10|e", "0|10|e", "0|10|p", "0|11|s", "0|10|t", "0|10|a", "0|10|g", "0|10|i",
        "0|10|n", "0|10|g", "0|11|i", "0|10|n", "0|10|f", "0|10|r", "0|10|a", "0|10|s", "0|10|t",
        "0|10|r", "0|10|u", "0|10|c", "0|10|t", "0|10|u", "0|10|r", "0|10|e", "0|11|s", "0|10|p",
        "0|10|e", "0|10|n", "0|10|d", "0|11|u", "0|10|n", "0|10|d", "0|10|e", "0|10|r", "0|11|$",
        "0|10|4", "0|10|5", "0|10|0", "0|11|p", "0|10|e", "0|10|r", "0|11|m", "0|10|o", "0|10|n",
        "0|10|t", "0|10|h", "0|10|.", "0|00|", "0|00|- A", "0|10|l", "0|10|e", "0|10|x", "0|10|:",
        "0|11|P", "0|10|u", "0|10|b", "0|10|l", "0|10|i", "0|10|s", "0|10|h", "0|11|t", "0|10|h",
        "0|10|e", "0|11|m", "0|10|i", "0|10|g", "0|10|r", "0|10|a", "0|10|t", "0|10|i", "0|10|o",
        "0|10|n", "0|11|c", "0|10|h", "0|10|e", "0|10|c", "0|10|k", "0|10|l", "0|10|i", "0|10|s",
        "0|10|t", "0|11|b", "0|10|e", "0|10|f", "0|10|o", "0|10|r", "0|10|e", "0|11|1", "0|10|7",
        "0|10|:", "0|10|0", "0|10|0", "0|11|U", "0|10|T", "0|10|C", "0|10|.", "0|00|- S", "0|10|a",
        "0|10|m", "0|10|:", "0|11|V", "0|10|e", "0|10|r", "0|10|i", "0|10|f", "0|10|y", "0|11|b",
        "0|10|a", "0|10|c", "0|10|k", "0|10|u", "0|10|p", "0|11|r", "0|10|e", "0|10|s", "0|10|t",
        "0|10|o", "0|10|r", "0|10|e", "0|11|l", "0|10|a", "0|10|t", "0|10|e", "0|10|n", "0|10|c",
        "0|10|y", "0|11|o", "0|10|n", "0|11|t", "0|10|h", "0|10|e", "0|11|s", "0|10|t", "0|10|a",
        "0|10|g", "0|10|i", "0|10|n", "0|10|g", "0|11|d", "0|10|a", "0|10|t", "0|10|a", "0|10|b",
        "0|10|a", "0|10|s", "0|10|e", "0|10|.",
    ],
    // case 105 (width=1)
    &[
        "0|00|O", "0|10|v", "0|10|e", "0|10|r", "0|10|v", "0|10|i", "0|10|e", "0|10|w", "0|00|T",
        "0|10|h", "0|10|e", "0|11|t", "0|10|e", "0|10|a", "0|10|m", "0|11|r", "0|10|e", "0|10|v",
        "0|10|i", "0|10|e", "0|10|w", "0|10|e", "0|10|d", "0|11|t", "0|10|h", "0|10|e", "0|11|v",
        "0|10|0", "0|10|.", "0|10|5", "0|11|r", "0|10|e", "0|10|l", "0|10|e", "0|10|a", "0|10|s",
        "0|10|e", "0|11|c", "0|10|h", "0|10|e", "0|10|c", "0|10|k", "0|10|l", "0|10|i", "0|10|s",
        "0|10|t", "0|11|a", "0|10|n", "0|10|d", "0|11|a", "0|10|g", "0|10|r", "0|10|e", "0|10|e",
        "0|10|d", "0|11|o", "0|10|n", "0|11|a", "0|11|t", "0|10|w", "0|10|o", "0|10|-", "0|10|d",
        "0|10|a", "0|10|y", "0|11|b", "0|10|u", "0|10|f", "0|10|f", "0|10|e", "0|10|r", "0|11|f",
        "0|10|o", "0|10|r", "0|11|f", "0|10|i", "0|10|n", "0|10|a", "0|10|l", "0|11|Q", "0|10|A",
        "0|10|.", "0|00|", "0|00|D", "0|10|e", "0|10|c", "0|10|i", "0|10|s", "0|10|i", "0|10|o",
        "0|10|n", "0|10|s", "0|00|- M", "0|10|o", "0|10|v", "0|10|e", "0|11|t", "0|10|h", "0|10|e",
        "0|11|r", "0|10|e", "0|10|l", "0|10|e", "0|10|a", "0|10|s", "0|10|e", "0|11|d", "0|10|e",
        "0|10|p", "0|10|l", "0|10|o", "0|10|y", "0|10|m", "0|10|e", "0|10|n", "0|10|t", "0|11|t",
        "0|10|o", "0|11|T", "0|10|h", "0|10|u", "0|10|r", "0|10|s", "0|10|d", "0|10|a", "0|10|y",
        "0|11|a", "0|10|t", "0|11|1", "0|10|5", "0|10|:", "0|10|0", "0|10|0", "0|11|U", "0|10|T",
        "0|10|C", "0|10|.", "0|00|- K", "0|10|e", "0|10|e", "0|10|p", "0|11|s", "0|10|t", "0|10|a",
        "0|10|g", "0|10|i", "0|10|n", "0|10|g", "0|11|i", "0|10|n", "0|10|f", "0|10|r", "0|10|a",
        "0|10|s", "0|10|t", "0|10|r", "0|10|u", "0|10|c", "0|10|t", "0|10|u", "0|10|r", "0|10|e",
        "0|11|s", "0|10|p", "0|10|e", "0|10|n", "0|10|d", "0|11|u", "0|10|n", "0|10|d", "0|10|e",
        "0|10|r", "0|11|$", "0|10|4", "0|10|5", "0|10|0", "0|11|p", "0|10|e", "0|10|r", "0|11|m",
        "0|10|o", "0|10|n", "0|10|t", "0|10|h", "0|10|.", "0|00|", "0|00|A", "0|10|c", "0|10|t",
        "0|10|i", "0|10|o", "0|10|n", "0|11|i", "0|10|t", "0|10|e", "0|10|m", "0|10|s", "0|00|- A",
        "0|10|l", "0|10|e", "0|10|x", "0|10|:", "0|11|P", "0|10|u", "0|10|b", "0|10|l", "0|10|i",
        "0|10|s", "0|10|h", "0|11|t", "0|10|h", "0|10|e", "0|11|m", "0|10|i", "0|10|g", "0|10|r",
        "0|10|a", "0|10|t", "0|10|i", "0|10|o", "0|10|n", "0|11|c", "0|10|h", "0|10|e", "0|10|c",
        "0|10|k", "0|10|l", "0|10|i", "0|10|s", "0|10|t", "0|11|b", "0|10|e", "0|10|f", "0|10|o",
        "0|10|r", "0|10|e", "0|11|1", "0|10|7", "0|10|:", "0|10|0", "0|10|0", "0|11|U", "0|10|T",
        "0|10|C", "0|10|.", "0|00|- S", "0|10|a", "0|10|m", "0|10|:", "0|11|V", "0|10|e", "0|10|r",
        "0|10|i", "0|10|f", "0|10|y", "0|11|b", "0|10|a", "0|10|c", "0|10|k", "0|10|u", "0|10|p",
        "0|11|r", "0|10|e", "0|10|s", "0|10|t", "0|10|o", "0|10|r", "0|10|e", "0|11|l", "0|10|a",
        "0|10|t", "0|10|e", "0|10|n", "0|10|c", "0|10|y", "0|11|o", "0|10|n", "0|11|t", "0|10|h",
        "0|10|e", "0|11|s", "0|10|t", "0|10|a", "0|10|g", "0|10|i", "0|10|n", "0|10|g", "0|11|d",
        "0|10|a", "0|10|t", "0|10|a", "0|10|b", "0|10|a", "0|10|s", "0|10|e", "0|10|.",
    ],
    // case 106 (width=5)
    &[
        "0|00|Overv",
        "0|10|iew",
        "0|00|The",
        "0|11|team",
        "0|11|revie",
        "0|10|wed",
        "0|11|the",
        "0|11|v0.5",
        "0|11|relea",
        "0|10|se",
        "0|11|check",
        "0|10|list",
        "0|11|and",
        "0|11|agree",
        "0|10|d on",
        "0|11|a",
        "0|11|two-d",
        "0|10|ay",
        "0|11|buffe",
        "0|10|r for",
        "0|11|final",
        "0|11|QA.",
        "0|00|",
        "0|00|Decis",
        "0|10|ions",
        "0|00|- Move",
        "0|11|the",
        "0|11|relea",
        "0|10|se",
        "0|11|deplo",
        "0|10|yment",
        "0|11|to",
        "0|11|Thurs",
        "0|10|day",
        "0|11|at",
        "0|11|15:00",
        "0|11|UTC.",
        "0|00|- Keep",
        "0|11|stagi",
        "0|10|ng",
        "0|11|infra",
        "0|10|struc",
        "0|10|ture",
        "0|11|spend",
        "0|11|under",
        "0|11|$450",
        "0|11|per",
        "0|11|month",
        "0|10|.",
        "0|00|",
        "0|00|Actio",
        "0|10|n",
        "0|11|items",
        "0|00|- Alex:",
        "0|11|Publi",
        "0|10|sh",
        "0|11|the",
        "0|11|migra",
        "0|10|tion",
        "0|11|check",
        "0|10|list",
        "0|11|befor",
        "0|10|e",
        "0|11|17:00",
        "0|11|UTC.",
        "0|00|- Sam:",
        "0|11|Verif",
        "0|10|y",
        "0|11|backu",
        "0|10|p",
        "0|11|resto",
        "0|10|re",
        "0|11|laten",
        "0|10|cy on",
        "0|11|the",
        "0|11|stagi",
        "0|10|ng",
        "0|11|datab",
        "0|10|ase.",
    ],
    // case 107 (width=6)
    &[
        "0|00|Overvi",
        "0|10|ew",
        "0|00|The",
        "0|11|team",
        "0|11|review",
        "0|10|ed the",
        "0|11|v0.5",
        "0|11|releas",
        "0|10|e",
        "0|11|checkl",
        "0|10|ist",
        "0|11|and",
        "0|11|agreed",
        "0|11|on a",
        "0|11|two-da",
        "0|10|y",
        "0|11|buffer",
        "0|11|for",
        "0|11|final",
        "0|11|QA.",
        "0|00|",
        "0|00|Decisi",
        "0|10|ons",
        "0|00|- Move",
        "0|11|the",
        "0|11|releas",
        "0|10|e",
        "0|11|deploy",
        "0|10|ment",
        "0|11|to",
        "0|11|Thursd",
        "0|10|ay at",
        "0|11|15:00",
        "0|11|UTC.",
        "0|00|- Keep",
        "0|11|stagin",
        "0|10|g",
        "0|11|infras",
        "0|10|tructu",
        "0|10|re",
        "0|11|spend",
        "0|11|under",
        "0|11|$450",
        "0|11|per",
        "0|11|month.",
        "0|00|",
        "0|00|Action",
        "0|11|items",
        "0|00|- Alex:",
        "0|11|Publis",
        "0|10|h the",
        "0|11|migrat",
        "0|10|ion",
        "0|11|checkl",
        "0|10|ist",
        "0|11|before",
        "0|11|17:00",
        "0|11|UTC.",
        "0|00|- Sam:",
        "0|11|Verify",
        "0|11|backup",
        "0|11|restor",
        "0|10|e",
        "0|11|latenc",
        "0|10|y on",
        "0|11|the",
        "0|11|stagin",
        "0|10|g",
        "0|11|databa",
        "0|10|se.",
    ],
    // case 108 (width=7)
    &[
        "0|00|Overvie",
        "0|10|w",
        "0|00|The",
        "0|11|team",
        "0|11|reviewe",
        "0|10|d the",
        "0|11|v0.5",
        "0|11|release",
        "0|11|checkli",
        "0|10|st and",
        "0|11|agreed",
        "0|11|on a",
        "0|11|two-day",
        "0|11|buffer",
        "0|11|for",
        "0|11|final",
        "0|11|QA.",
        "0|00|",
        "0|00|Decisio",
        "0|10|ns",
        "0|00|- Move",
        "2|11|the",
        "2|11|relea",
        "2|10|se",
        "2|11|deplo",
        "2|10|yment",
        "2|11|to",
        "2|11|Thurs",
        "2|10|day",
        "2|11|at",
        "2|11|15:00",
        "2|11|UTC.",
        "0|00|- Keep",
        "2|11|stagi",
        "2|10|ng",
        "2|11|infra",
        "2|10|struc",
        "2|10|ture",
        "2|11|spend",
        "2|11|under",
        "2|11|$450",
        "2|11|per",
        "2|11|month",
        "2|10|.",
        "0|00|",
        "0|00|Action",
        "0|11|items",
        "0|00|- Alex:",
        "2|11|Publi",
        "2|10|sh",
        "2|11|the",
        "2|11|migra",
        "2|10|tion",
        "2|11|check",
        "2|10|list",
        "2|11|befor",
        "2|10|e",
        "2|11|17:00",
        "2|11|UTC.",
        "0|00|- Sam:",
        "2|11|Verif",
        "2|10|y",
        "2|11|backu",
        "2|10|p",
        "2|11|resto",
        "2|10|re",
        "2|11|laten",
        "2|10|cy on",
        "2|11|the",
        "2|11|stagi",
        "2|10|ng",
        "2|11|datab",
        "2|10|ase.",
    ],
    // case 109 (width=20)
    &[
        "0|00|Overview",
        "0|00|The team reviewed",
        "0|11|the v0.5 release",
        "0|11|checklist and agreed",
        "0|11|on a two-day buffer",
        "0|11|for final QA.",
        "0|00|",
        "0|00|Decisions",
        "0|00|- Move the release",
        "2|11|deployment to",
        "2|11|Thursday at 15:00",
        "2|11|UTC.",
        "0|00|- Keep staging",
        "2|11|infrastructure",
        "2|11|spend under $450",
        "2|11|per month.",
        "0|00|",
        "0|00|Action items",
        "0|00|- Alex: Publish the",
        "2|11|migration",
        "2|11|checklist before",
        "2|11|17:00 UTC.",
        "0|00|- Sam: Verify backup",
        "2|11|restore latency on",
        "2|11|the staging",
        "2|11|database.",
    ],
    // case 110 (width=40)
    &[
        "0|00|Overview",
        "0|00|The team reviewed the v0.5 release",
        "0|11|checklist and agreed on a two-day buffer",
        "0|11|for final QA.",
        "0|00|",
        "0|00|Decisions",
        "0|00|- Move the release deployment to",
        "2|11|Thursday at 15:00 UTC.",
        "0|00|- Keep staging infrastructure spend",
        "2|11|under $450 per month.",
        "0|00|",
        "0|00|Action items",
        "0|00|- Alex: Publish the migration checklist",
        "2|11|before 17:00 UTC.",
        "0|00|- Sam: Verify backup restore latency on",
        "2|11|the staging database.",
    ],
    // case 111 (width=80)
    &[
        "0|00|Overview",
        "0|00|The team reviewed the v0.5 release checklist and agreed on a two-day buffer for",
        "0|11|final QA.",
        "0|00|",
        "0|00|Decisions",
        "0|00|- Move the release deployment to Thursday at 15:00 UTC.",
        "0|00|- Keep staging infrastructure spend under $450 per month.",
        "0|00|",
        "0|00|Action items",
        "0|00|- Alex: Publish the migration checklist before 17:00 UTC.",
        "0|00|- Sam: Verify backup restore latency on the staging database.",
    ],
];

// hangul-ok-end

fn dump_screen(lines: &[StyledSpanLine], theme: Theme) -> Vec<String> {
    let heading_style = theme.primary_bold();
    let body_style = theme.body();
    lines
        .iter()
        .map(|spans| match spans.as_slice() {
            [] => String::new(),
            [(text, style)] if *style == heading_style => format!("H|{text}"),
            [(text, style)] if *style == body_style => format!("B|{text}"),
            [(text, style)] => panic!("unexpected screen span style {style:?} for {text:?}"),
            many => panic!(
                "expected at most 1 span per screen line, got {}",
                many.len()
            ),
        })
        .collect()
}

fn dump_selectable(lines: &SelectableLines) -> Vec<String> {
    lines
        .as_slice()
        .iter()
        .map(|line| {
            assert!(
                line.copyable,
                "expected markdown selectable line to be copyable: {line:?}"
            );
            assert_eq!(
                line.timestamp, None,
                "expected markdown selectable line timestamp to be None: {line:?}"
            );
            assert_eq!(
                line.row_index, None,
                "expected markdown selectable line row_index to be None: {line:?}"
            );
            format!(
                "{}|{}{}|{}",
                line.x_offset,
                u8::from(line.continued),
                u8::from(line.join_with_space),
                line.text
            )
        })
        .collect()
}

#[test]
fn golden_screen_matches_expected() {
    let theme = Theme::Dark;
    assert_eq!(CASES.len(), EXPECTED_SCREEN.len());
    for (idx, (&(markdown, width), &expected)) in
        CASES.iter().zip(EXPECTED_SCREEN.iter()).enumerate()
    {
        let actual_a = dump_screen(
            &crate::markdown::markdown_styled_lines(markdown, width, theme),
            theme,
        );
        assert_eq!(
            actual_a, expected,
            "screen A mismatch on case #{idx} (width={width})"
        );

        let actual_b = dump_screen(
            &crate::markdown::markdown_styled_lines(markdown, width, theme),
            theme,
        );
        assert_eq!(
            actual_b, expected,
            "screen B mismatch on case #{idx} (width={width})"
        );
    }
}

fn selectable_for_markdown(markdown: &str, width: usize) -> SelectableLines {
    let notes = rtt_core::NotesView {
        summary: rtt_core::SummaryState::Done {
            at: rtt_core::Timestamp::from_millis(0),
            markdown: markdown.to_string(),
        },
        ..rtt_core::NotesView::default()
    };
    let mut sel = SelectableLines::new();
    crate::selection::fill_summary_body_selectable(&mut sel, &notes, width);
    sel
}

#[test]
fn golden_selectable_matches_expected() {
    assert_eq!(CASES.len(), EXPECTED_SELECTABLE.len());
    for (idx, (&(markdown, width), &expected)) in
        CASES.iter().zip(EXPECTED_SELECTABLE.iter()).enumerate()
    {
        let sel = selectable_for_markdown(markdown, width);
        let actual = dump_selectable(&sel);
        assert_eq!(
            actual, expected,
            "selectable C mismatch on case #{idx} (width={width})"
        );
    }
}

#[test]
fn invariant_i1_screen_and_selectable_lockstep() {
    let theme = Theme::Dark;
    for (idx, &(markdown, width)) in CASES.iter().enumerate() {
        let screen = crate::markdown::markdown_styled_lines(markdown, width, theme);
        let sel = selectable_for_markdown(markdown, width);

        assert_eq!(
            screen.len(),
            sel.len(),
            "I-1 line count mismatch on case #{idx} (width={width})"
        );

        for (line_idx, (spans, sline)) in screen.iter().zip(sel.as_slice().iter()).enumerate() {
            if spans.is_empty() {
                assert!(
                    sline.text.is_empty() && sline.x_offset == 0,
                    "I-1 blank mismatch on case #{idx} line {line_idx}: {sline:?}"
                );
            } else {
                assert_eq!(
                    spans.len(),
                    1,
                    "I-1 expected single span on case #{idx} line {line_idx}"
                );
                assert!(
                    !sline.text.is_empty() || sline.x_offset != 0,
                    "I-1 non-blank screen line matched blank selectable line on case #{idx} line {line_idx}"
                );
                let expected_text = format!("{}{}", " ".repeat(sline.x_offset), sline.text);
                assert_eq!(
                    spans[0].0, expected_text,
                    "I-1 text mismatch on case #{idx} line {line_idx}"
                );
            }
        }
    }
}
