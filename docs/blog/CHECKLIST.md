# Before publishing a blog post

Blog posts are public the moment they are pushed, and a screenshot cannot be
scanned the way text is: `scripts/check-secrets.py` reads the Markdown, not
the pictures. Check each of these yourself.

## Names, addresses and keys

- [ ] Every Tailscale address is the example `100.64.0.10` (a second device:
      `100.64.0.11`). Never a real device's address, in text or in a picture.
- [ ] Every access key is a placeholder from `scripts/secret-allowlist.txt`,
      or made up so it is obviously fake (`ContohKunci...`). A key you used
      while writing is retired: restart that share so it gets a new one.
- [ ] No real user names, device names, email addresses or home folders:
      write `nama`, `C:\Users\nama\...`, `/home/nama/...`.
- [ ] No Google OAuth client secrets, tokens or file IDs from a real Drive.

## Screenshots

[scripts/docs](../../scripts/docs/README.md) re-takes the screenshots of
the existing posts; start a new post's script from one of them.

- [ ] Taken from a demo share on `127.0.0.1` with demo data and an example
      key, never from a real share. The address is rewritten to
      `100.64.0.10:7433` and folders to `D:\Dari-Spark` or
      `C:\Users\nama\...` before the picture is drawn.
- [ ] Look at every picture at full size before committing it: window
      titles, tab names, the taskbar, notifications and the address bar can
      all show a real name or address.
- [ ] Any scheduled task, stored key or log a screenshot created is removed
      afterwards (`--unschedule`, `key forget`).

## Before `git push`

- [ ] `python3 scripts/check-secrets.py` passes (it also runs on every push).
- [ ] The post says which Jalantol version it was written for, and marks
      what needs a newer one.
- [ ] The footer says how the screenshots were made.
