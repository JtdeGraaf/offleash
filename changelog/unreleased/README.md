# Release notes

What users notice, in one small file per pull request. Give it a name that says what it is about, such as
`short-branch-names.md`. Every line is one note:

```
New: **Notes:** save a comment as a note, and your agent checks later changes for the same thing.
Better: Settings have their own page, with a search.
Fixed: Short branch names, such as main, are no longer cut off.
```

- Write for somebody who uses Offleash and never saw its code. Say what they can do now, not what changed inside.
- One or two sentences on one line. No links to pull requests: the release lists those itself.
- Something users don't notice has no file. For a `feat` or `fix`, the pull request then says `No release note:` with the
  reason, on a line of its own. A step of a stack does that too, and the last one has the note.

A release moves these files to a folder with its version. This one stays, because git needs it to keep `unreleased` apart
from the folder of a version.

`bash scripts/release-notes.sh unreleased` shows what the next release will say.
