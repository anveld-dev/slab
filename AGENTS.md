# Working on Slab

`src/` is the library, `tool/` the `slab` program. [README.md](README.md#whats-where) says what else is where.

- Run `blood test --release` before you call a change finished. While you work, name the test files you need.
- Speed is what this format is for. Before and after a change to a fast path, time it with [`bench`](compare/README.md#running-it): `race`, `record`, `encode` or `speed`.
- Autopsy pins a commit of this. A change to something public can break it, so
  say so in the commit.
- No symbolic links: Blood won't fetch a package that has one.

## bandage

Run `bandage .` before you call a change to the Blood code finished. It takes well under a second and needs no build. It
finds dead code, dependency cycles, repeated code and hard-to-follow functions.

- **Errors:** fix what your change caused. Something you are still building may be unused for now. If so, say so.
- **Warnings:** judgment calls. Speed comes first in this format, so a repeated or long fast path can stay.
- `bandage explain RULE` says what a rule means. `bandage trace NAME` says why a definition is live or dead.
- To keep something on purpose, write `// bandage-ignore-next-line RULE -- why` on the line above it.
- `bandage watch .` reports what each save changed.

Settings are in `bandage.toml`. If the command is missing, get it from https://github.com/anveld-dev/bandage#quickstart.
