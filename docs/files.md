# File manager

Open a server's **Files** page (needs the `files` permission on that server; viewers never get it).
Everything happens inside the server's own folder (`CRAFTD_DATA_DIR/servers/<id>`); nothing outside it can be reached.

- **Browse:** click folders, use the breadcrumb to go back. Folders are listed first. At most 5000 entries per folder are shown.
- **Edit:** text files up to 5 MB (UTF-8, no binary data) open in a code editor with highlighting for `.properties`, `.json`, `.yml`/`.yaml` and `.toml`. `Ctrl`/`Cmd`+`S` saves. Saving is atomic and keeps the file's owner and mode. In `server.properties`, ports and RCON keys are reset by craftd on the next start; prefer the [settings editor](server-properties.md).
- **Upload:** button or drag and drop, with progress. Uploads are streamed to disk (never held in memory) and limited by `CRAFTD_MAX_UPLOAD_MB` (default 100 MB per file). An existing file is only replaced after confirmation.
- **Download, rename/move, delete, new folder, new file.** Deleting a folder deletes everything in it.
- **Extract ZIP archives** into the archive's folder. Existing files are never overwritten (the extraction is refused instead).

Every change (save, upload, rename, delete, new folder, extract) is written to the audit log with the path; file contents are never logged.

## Security

- Paths are relative to the server folder. Absolute paths, `.`/`..`, backslashes, NUL and control characters are refused. Paths are URL-decoded exactly once.
- craftd opens every path one folder at a time from the server folder with `O_NOFOLLOW`, so a folder swapped for a link while craftd works on it cannot redirect it elsewhere.
- **Symbolic links are never followed**, whether they point inside or outside the server folder. They are listed (marked "Link") and can only be renamed or deleted; deleting removes the link, never its target.
- FIFOs and device files are listed but never opened.
- New names (uploads, new files and folders, rename targets) must not contain `/ \ : * ? " < > |` or control characters, nor start or end with a space; at most 255 bytes.
- There is no file-type blocklist: Minecraft servers need `.jar` files, and the server container is the isolation boundary. Uploads are limited by size instead.
- **ZIP extraction** refuses the whole archive if any entry has an unsafe name (absolute, `..`, backslash, not UTF-8), is a symlink or is encrypted. Zip bombs are stopped by limits checked before anything is written: at most 20 000 entries, 4 GB extracted in total, and a compression ratio of at most 200:1 for entries above 1 MB. Declared sizes are not trusted; an entry larger than declared aborts the extraction and the files written so far are removed.
