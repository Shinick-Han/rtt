# Release notes

Each release tag `vX.Y.Z` must have a matching notes file at `release-notes/vX.Y.Z.md` before pushing the tag. The release workflow (`.github/workflows/release.yml`) fails early if the file is missing or its first line does not follow the heading format.

## Format

Write release notes in English using the following structure:

1. **First line**: `# <short English title>` (for example, `# live notes`). The workflow extracts this heading to form the GitHub Release title `rtt <version> — <title>`.
2. **Blank line**.
3. **Body**: Concise list of changes, followed by the Install and Update commands.

Do not include a SHA256 line in the committed file. The release workflow computes the SHA256 checksum of `rtt.exe`, attaches `SHA256SUMS.txt`, and appends the SHA256 line to the end of the GitHub Release body automatically.

## Example

```markdown
# live notes

- Added automatic live key points and on-demand summaries in the Notes tab.
- Added incremental export to Obsidian and Notion.

Install: `npm i -g @bitefoundry/rtt`
Update: `npm update -g @bitefoundry/rtt`
```

## Policy

- Do not retroactively create notes files for releases published before this workflow was introduced (such as `v0.5.0` and earlier).
