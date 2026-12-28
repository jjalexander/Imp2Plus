# Rules for AI agents

## Keep what is learned about the original game out of this repo

This repo is public. Don't add notes about how the original game works inside, about its crashes and their causes, or
about how they were found: not to files, commit messages, issues or releases. In the code, comments say only what
someone needs to understand the patch.

`documentation/known-problems.md` is only a list of bugs in the original exe, one line each. Problems that come from
Windows, GOG's additions, a player's PC or Imp2Plus itself don't belong there.

## Mention every new feature in the README and in the release notes

Add each new feature to the "Features" list in `README.md`, and to the notes of the release that brings it. Do
this without being asked. The same goes for each fix of a bug that players can notice, in the "Bug fixes" lists.

## Never download the release files

Do not download the files of this repo's GitHub releases, not even to test them or to check an upload. Every
download raises the public download count, which should show only people who use the patch. This covers
`gh release download`, opening or fetching a `releases/download/...` or `releases/latest/download/...` link,
and fetching a file through the API.

- To get the program, build it: `cargo build --release`.
- To check an upload, compare the size and the SHA-256 checksum that GitHub reports with the local build. This
  does not count as a download:

  ```
  gh api repos/jjalexander/Imp2Plus/releases --jq '.[].assets[] | {name, size, digest, download_count}'
  ```
