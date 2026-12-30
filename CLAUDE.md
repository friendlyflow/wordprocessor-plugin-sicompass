# Project Instructions

wordprocessor-plugin-sicompass is the word processor for
[sicompass](https://github.com/friendlyflow/sicompass). Work on it is usually
driven from a sicompass checkout next to this one (`../sicompass`), whose
`/commit-and-push`, `/release`, `/sync` and `/update-cargo` take this repo's
name as their first argument and then follow the skills in this repo's
`.claude/skills/`.

It is a sicompass **plugin process**: a program (`src/main.rs`) built with the
SDK's `plugin` feature, which sicompass starts and talks to over its stdin and
stdout. The Store installs it from this repo's GitHub releases, one build per
platform. It declares `filesystem ["/"]`, because it reads and writes
documents anywhere below the `wordprocessorPath` setting. That is a
declaration the user approves, never a sandbox. The plugin platform is
described in `../sicompass/docs/plugin-platform.md` and
`../sicompass/docs/process-plugins.md`.

- `plugin.json` is the manifest. Its `name` (`wordprocessor`) is also the
  install folder, and its `version` must equal the release tag. `"markup":
  true`: its rows are HTML-named markup.
- `locales/<lang>.ftl`, every id prefixed `wordprocessor-`, in all four
  languages, with no em dashes and no semicolons (a test holds that, and that
  every id the code asks for exists). `wordprocessor-tutorial` to `-5` are the
  paragraphs the sicompass tutorial shows for it. Keep them true in the same
  change as a key, a command or what is said.

## Architecture

- **The spreadsheet's way of working.** The folder view, the `@N` paths, the
  `.ff` editing (`<src=N>` replaces, `<srcins=M>` inserts, an empty `old`
  appends), the undo ops and the trash match `../spreadsheet-plugin-sicompass`,
  which is the reference when in doubt.
- **A document** (`src/doc.rs`) is a `.ff` tree: the `header` node first (its
  children `key: value` settings, unknown keys kept), then a node per
  paragraph, its content one HTML block (`<p class="title">…</p>`, `<h1>`,
  `<div class="picture medium"><img …></div>`). A paragraph's children are its
  list items, and its class `numbers` or `bullets` picks their marker. A tree
  without a header is given one in memory (`Document::new`), written with the
  next change.
- **Rows.** A paragraph row is its block round an `<input>` holding `<src=N>`
  and its inline markup, so the list shows it styled (a `<style>` row from
  `styles::style_sheet` ends every level). `i` edits the text only: the app
  fills the field with `markup::field_text`, and `commit_edit` merges the plain
  text back with `src/rich.rs` (a character diff, so typed characters take the
  formatting round them and pictures stay put). Never show tags in Insert. A picture paragraph's field is its description. A picture's `src` is
  relative to the document in the file and absolute in the rows (the app
  resolves a relative one against its own folder): `rewrite_pictures` with
  `absolute` going out, `relative` coming back in `commit_edit`.
- **Containers** (`Block::is_container`): a table's `row`, a `cell` with several
  blocks, `page-header` and `page-footer`. Their children are blocks, not list
  items, so `doc::walk` gives a row one entry in the flow and `file_rows` gives
  their children no marker. A cell of one paragraph is that paragraph, with the
  cell's classes on it. A container's row (`src/rows.rs`) has no `<input>`: it shows
  what is in it, with `<id>N</id>` for the app to tell two rows that read the same
  apart, and `<src=N>` for the commands (`rows::number_of` finds it anywhere in the
  row). It must hold no link and at most one picture, or Right goes through those
  instead of into the row. A space goes between two cells, which is not drawn but
  keeps their words apart in speech. `styles::level_sheet` makes the CSS for the
  classes with a value (`cols-30-70`, `fill-e0e0e0`) that a level has.
- **Row numbers.** At the top, row 0 is the header node itself (shown as the
  `header` Obj) and paragraph `p` is row `p`. Below, row 0 is a header row and
  item `p` is row `p + 1` (`rows_of`, `paragraph_of_rows`). The `<style>` row
  is taken out by the app and counts for nothing. It goes last: the app moves
  its cursor up for every style row it takes out above it, which after an edit
  (when the cursor already counted without it) would move it off its row.
- **The header** (`inner == [HEADER]`): the hash, radios for size and
  orientation (`on_radio_change`, matched by their localized labels), and
  `<input>key: value</input>` rows, committed through `Settings::set`. Every
  settings change, and every command, is one `OP_REPLACE` (the node before and
  after) so it undoes as one step.
- **`styles.rs` is the extension point.** One table entry per paragraph style,
  alignment, span class and picture size, read by the list's CSS, the layout,
  the PDF, the HTML and the commands. A new style is one entry plus its
  `wordprocessor-cmd-style-<id>` label in four languages.
- **Commands go by their label.** The app shows a command exactly as
  `commands()` names it, so it names each by its `wordprocessor-cmd-<id>`
  label, and `handle_command` maps a label back to its id (`command_ids`). Two
  commands may not share a label in any language (a test holds that).
- **Ctrl+: in Insert** (protocol 1.8, `field_actions` and
  `apply_field_action`): `src/actions.rs`. The paragraph is found from
  `FieldContext.row` (the row as sent when Insert began), the typed text is
  merged and the format applied (`Rich::format`, character offsets), and it is
  saved at once as one undo step, with `refresh` set so the list shows it when
  Insert ends. The field comes back unchanged. Nothing in the header.
- **Colours must be readable in both schemes.** The app replaces a colour with
  less than 4.5:1 contrast by its text colour, so each colour class has a
  light shade for the dark list (`SpanClass::on_dark`, under
  `@media (prefers-color-scheme: dark)`), and a test checks every pair.
- **Fonts are radio groups** (`RADIOS`: size, orientation, font, heading
  font), listing `fonts::families()`, with a document's font that is not
  installed kept first.
- **One layout, two outputs.** `layout::lay_out` breaks lines in points,
  measured with `sicompass_sdk::fonts` (feature `system-fonts`), the same lookup
  the app draws `CanvasOp::StyledText` with. The page on `d` (`src/page.rs`, a
  `CanvasSize::Fit` canvas, protocol 1.6) and the PDF (`src/pdf.rs`,
  pdf-writer and subsetter) both draw that layout. A missing family is the
  app's DejaVu Sans Mono, bundled in `fonts/` for measuring and embedding.
  Tests lay out with `FontSet::app_only()` so they do not depend on what is
  installed. A font of a known kind that is missing gets a stand-in of that kind
  (`fonts::kind_of`).
- **What a page has besides its text** is laid out per page, after the text: the
  header and footer nodes (`layout::Running`), or the header's `page-number`. A
  picture there with an `at-x-y-w` class stands on the paper itself, in
  millimetres, and takes no room. A row is laid out in strips, one a cell, and cut
  between lines where the page ends (`Strip::place`).
- **How a style looks in one document** is a setting named after the style's id
  (`styles::Look`, `Settings::resolve`), so the header shows and edits it.
- **Office files are read-only** (`src/import/`, zip and quick-xml). Their
  pictures go to a folder of the plugin's own under the temp folder while
  open, removed at `cleanup`. Save as .ff and save as HTML read the file again
  with the pictures written to `<name>-pictures` beside it.
  Both readers make `Para`s and share what comes after: `import/floats.rs` gives
  boxes and floating pictures a place in the one column of blocks (side by side is a
  row, and the empty paragraphs that made room for them go), `import/looks.rs` lets
  the paragraphs vote on the document's font, size and spacing and on how each style
  looks, and `table_of` makes rows. Every file of the user's must keep all its text:
  compare letters, not only pages, after a change here.
- **A file that cannot be opened** is a `Document::failed`: read-only, its one
  row saying why. The app goes into a file's row whatever the plugin answers, so
  an error alone leaves it showing the folder again. For the same reason
  `canvas_spec` always answers one: with no page, its first frame leaves.
- **A PDF is read-only too** (`src/import/pdf.rs`, pdf-extract). It gives
  letters with their place and size, and the reader makes lines, paragraphs,
  headings and lists of them. `import/pdf/arrange.rs` puts the lines of a page in
  reading order first: boxes under headings side by side, and table rows, whose
  lines are `alone` (a paragraph already). Its rules go by place and size only,
  never by words. A page with no text is drawn with hayro and shown
  as a picture. Pages are done several at a time (`at_once`), as the app waits.
  pdf-extract panics on PDFs it does not expect, so each page is read and drawn
  under `catch_unwind`, which needs `panic = "unwind"` (the
  default) in the release profile. `d` shows the pages as hayro draws them
  (`import/pdf/pages.rs`), not our layout. The app takes a canvas's pictures only
  as it opens, and in one message of at most 64 MiB (`page::PICTURE_BYTES`, over it the app
  ends the plugin), so only the pages near the one opened on are drawn,
  and the others are their text in place. Save as PDF is refused on a PDF, as it would
  write over the original.

## Environment (Nix)

The toolchain comes from the flake dev shell in [flake.nix](flake.nix): Rust
from rust-overlay with this computer's plugin target (static musl on Linux,
which nixpkgs' rustc has no `std` for) and `jq`. Nothing is installed
system-wide.

- **Check once per session**, then stick with the answer: `command -v cargo`.
  - Non-empty: the shell is inside `nix develop`, so run `cargo ...` directly.
  - Empty: prefix every toolchain command with `nix develop -c`.
- `nix develop -c <cmd>` prints a `warning: Git tree ... is dirty` line on
  stderr first. That warning is noise, not a failure.
- Evaluate the flake through `git+file://$PWD`, never a plain path (a plain path
  copies `target/` into the store and hangs), and always under `timeout`.
- The version lives in `plugin.json` and in `[package] version` in `Cargo.toml`.
  Bump both together.

## Generated files that are committed

- `tests/fixtures/sample.{docx,odt}`: made by pandoc from `in.md` (with
  `square.png`). Regenerate them only when `in.md` changes. `sample.pdf` is
  `soffice --headless --convert-to pdf sample.docx`.
- `THIRD-PARTY-LICENSES.html`: `cargo about generate about.hbs -o
  THIRD-PARTY-LICENSES.html` (cargo-about 0.9.2, the version the `licenses.yml`
  workflow pins). Regenerate and commit it with any dependency change. The
  workflow fails if it drifts.

## Code Style

Follow standard Rust idioms. Use `#[allow(...)]` sparingly and only when
justified. In `README.md`, do not use em dashes or semicolons. Use commas
instead, or split into separate sentences.

## Testing

- After implementing changes, always run the tests before finishing:
  `cargo test`, `cargo clippy --all-targets -- -D warnings`, and
  `./scripts/release-plugin.sh --dry-run`, which also builds this computer's
  release and verifies it the way the Store will.
- When adding new code, write or update tests.
- If tests fail, fix the code. Never leave a task with failing tests.

## Test Integrity

- Never remove or weaken test assertions to make a failing test pass. Fix the
  code instead.
- If a test itself is genuinely wrong and needs changing, **ask the user
  first** before modifying it.

## Releasing

A release is a `vX.Y.Z` tag on `main`, equal to `plugin.json`'s version. See
`.claude/skills/release/SKILL.md`. The release workflow signs with the
`PLUGIN_SIGNING_KEY` secret and checks it against the `PLUGIN_PUBLIC_KEY`
variable, the key the sicompass store list names. The secret key file is
`~/.config/sicompass/plugin-keys/wordprocessor.key` on the maintainer's
machine. Never print, copy or commit it.

`minAppVersion` in `plugin.json` must be the first sicompass release that speaks
protocol 1.8 (field actions, `StyledText`). It says 0.2.12 until then, so the
local debug build (still 0.2.12) loads it. Raise it to that release when this
plugin is first released. The SDK comes from crates.io (the
source is `../sicompass-plugin-sdk`). The `[patch]` in `Cargo.toml` is for
working on them together, and is commented out on main. Move `SDK_TAG` in the
workflows to the SDK release with protocol 1.8 before the first release.
