# Reference library

Source of the projects researched for PatchWork, kept locally so design and implementation work
can read real code instead of guessing. Index and usage: skill `.claude/skills/reference-library`.

- `manifest.json` — every reference: id, URL, area, why it is here (committed).
- `lock.json` — commit, date and path of each clone (committed, written by the script).
- `<id>/` — shallow clones (git-ignored). Never built or executed from here.

```powershell
powershell -ExecutionPolicy Bypass -File scripts/references.ps1            # clone missing
powershell -ExecutionPolicy Bypass -File scripts/references.ps1 -Update    # refresh all
powershell -ExecutionPolicy Bypass -File scripts/references.ps1 -Root E:\pw-references   # clones on another drive
```

`PW_REFERENCES_DIR` does the same as `-Root`. Nif Kit, the base, is local at `J:\NifKit\NifKit`.
