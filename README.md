# wordprocessor-plugin-sicompass

*A word processor for Sicompass, written as a list of paragraphs.*

This plugin is part of [Sicompass](https://github.com/friendlyflow/sicompass), a
keyboard-first, accessibility-first way to use your entire computer.

## What it does

The word processor walks your folders the way the spreadsheet does. It starts in
the folder the word processor path setting names (your home folder at first),
and Left stops there. It lists the folders, then the documents: `.ff` files,
which it reads and writes, and Word (`.docx`), OpenOffice (`.odt`) and PDF
(`.pdf`) files, which it only reads.

- **Make a document.** In a folder, Ctrl+A or Ctrl+I and a name make `name.ff`,
  with a meta and one empty paragraph. A name ending in `:` makes a folder.
- **Rename and delete.** `i` renames a file or folder, and Ctrl+D moves it to
  the trash. Ctrl+Z brings it back.

Right opens a document. There is a row for each paragraph,
shown in its style: a title is large, a heading bold, a quote in
italics. A list's items are the paragraph's children, so Right goes into them.

```
letter.ff
  meta                 the settings of the whole document, and its hash
  Notes                a title
  Steps                a numbered list
    meta
    1. Open it         its items, its children
    2. Read it
  Last                 a paragraph
```

The `meta` rows are hidden until you press `m`, and `m` hides them again.

- **Write.** `i` edits a paragraph and Enter keeps it. Every edit is saved at
  once. Ctrl+A and Ctrl+I write a new paragraph after or before the one you are
  on, and Ctrl+D deletes it. Ctrl+Z and Ctrl+Y undo and redo.
- **Format text.** You type plain text, and Insert never shows a tag. In
  Insert mode, highlight text with Shift and the arrows, and Ctrl+: lists bold,
  italic, underline, highlight, red, blue, green and remove formatting, and
  link when the highlighted text is an address (`https://...`, `www....` or an
  e-mail address). Enter on one formats the text at once, and the list shows it
  when you leave Insert. Typing next to formatted text keeps its formatting.
  With nothing highlighted, Ctrl+: lists the pictures in the document's folder
  and its folders, and Enter puts one in after the paragraph.
- **Style paragraphs.** The command list (`:`) has the paragraph styles (normal
  text, title, heading 1 to 3, small text, quote), the alignments, bulleted list
  and numbered list, the picture sizes (small, medium, large and as wide as the
  text), and new page before this.
- **The page.** `d` shows the page as it prints, on the paragraph you are on,
  in the document's own fonts. Up and Down, Page Up and Page Down, Home, End
  and the mouse wheel turn the pages, and the screen reader says the page
  number and its text. Escape or Enter goes back to the list, on the first
  paragraph of that page.
- **Save as.** Save as PDF and save as HTML write `name.pdf` and `name.html`
  beside the document. The PDF is laid out exactly as the page, its fonts
  subset and embedded.

## The meta

The first row of a document is its meta, which `m` shows and hides. It holds the
settings of the whole document, each a row of the form
`name: value`. The names stay in English, as in the file.

| Setting | Means | New documents |
|---|---|---|
| `size` | the page size: A4, A5, Letter or Legal | A4 |
| `orientation` | portrait or landscape | portrait |
| `margin` | the margin on every side, in millimetres | 25mm |
| `font` | the text's font family | Liberation Serif |
| `heading-font` | the headings' family, the text's when empty | empty |
| `font-size` | the text's size, in points | 11pt |
| `line-height` | the space between lines, as a share of the size | 1.3 |

The page size, the orientation, the font and the heading font are choices to
pick from: Right goes into one and Enter picks. The fonts listed are the
computer's own, with the document's font first when it is not installed. The
rest are rows edited with `i`. A setting the word processor does not know is
kept as it is.

A document read from Word or OpenOffice can have more of them, which are then
rows to edit too. In a document of your own, the text editor can add them, as
lines under `meta`:

| Setting | Means |
|---|---|
| `margin-top`, `margin-bottom` | the margin above and below, when it is not that of the sides |
| `page-number` | the page's number by itself, such as `bottom center`, with `not-first` to leave it off the first page |
| `heading1`, `title`, `normal`, `list` and so on | how a style looks, such as `14pt bold #1c6c73 before 18pt after 12pt` |

### Fonts

The fonts are the computer's own, found by family name on Linux, macOS and
Windows. A document made on another computer may name a font that is not
installed. Then a font made to the same widths stands in, so the lines break
where they did, and the meta says which one:

| Asked for | Stands in |
|---|---|
| Times New Roman | Liberation Serif, Tinos, TeX Gyre Termes |
| Arial, Helvetica | Liberation Sans, Arimo |
| Courier New | Liberation Mono, Cousine |
| Calibri | Carlito |
| Cambria | Caladea |

With none of them, the page and the PDF use DejaVu Sans Mono, the font
Sicompass draws its lists in.

## The `.ff` file

A document is a `.ff` tree, the format the text editor also edits
(`sicompass_sdk::ff`). The root's first node is `meta`, whose children are the
settings. Every other node is a paragraph, its content one HTML block:

```
meta
  size: A4
  font: Liberation Serif
<p class="title">Notes</p>
<p class="numbers">Steps</p>
  <p>Open it</p>
  <p>Read it</p>
<div class="picture medium"><img src="cat.jpg" alt="a cat"></div>
```

A table's row is a `div` with class `row`, its cells the nodes in it, and the
rows after each other are the table:

```
<div class="row cols-30-70"></div>
  <p>Name</p>
  <div class="cell fill-e0e0e0"></div>
    <p>A cell</p>
    <p>with two paragraphs</p>
<div class="page-footer"></div>
  <p class="right">{page} of {pages}</p>
```

| Class | Means |
|---|---|
| `cols-30-70` | on a row: how wide its columns are, in hundredths of the text |
| `span-2` | on a cell: how many columns it takes |
| `fill-e0e0e0` | on a cell: its colour |
| `merged` | on a cell: it goes on from the cell above |
| `plain` | on a row or a cell: no lines round it |
| `page-header`, `page-footer` | at the top or bottom of every page, with `first` of the first page only |
| `start-4` | on a list: the number its first item has |

A picture's `src` is relative to the document's folder, as in HTML. The plugin
changes only the nodes you edit, so a `.ff` file made in the text editor keeps
everything in it. A node that is not one HTML block reads as a paragraph of its
text.

## Word, OpenOffice and PDF files

These open read-only, in the same list and on the same page. Of a Word or
OpenOffice file, these are read:

- the headings with their numbers, the title, quotes, and how the document sets
  them: their size, their colour and the space round them
- bold, italic, underline, highlights, colours and links
- lists, with the number they start at
- tables, with their merged and coloured cells
- text boxes. Boxes next to each other become a row, as in a table
- what is at the top and bottom of every page, with the page's number, and what
  only the first page has
- pictures, page breaks, page size, margins and fonts
- footnotes and endnotes, at the end of the document, with their number in the
  text

Comments, columns, small capitals, the arrows and lines of a drawing, and the
colour of a table's lines are not read. The page can break in another place than
it does in Word, as it does between any two word processors.

A table's row is one row in the list, its cells side by side as on the page.
Right goes in, where each cell is a row of its own. The page header and the page
footer are rows before the text.

A PDF holds letters at places on a page, not paragraphs, so its text is put back
together from where the letters are: its paragraphs, its headings by their size,
and its lists. A poster with headings side by side is read box by box, and a row
of a table is one paragraph, its cells apart by `|`. Its links and its bold and
italic are not read. A PDF does not say in what order it is read, so an unusual
page can come out in another order than you would read it.

`d` shows the pages of a PDF as they look, pictures and all. In a long one the
pages near the one you open on are drawn, about twelve, and the others show their
text in its place. Escape and then `d` draws the pages near the one you are on. A
page with no text, such as a scan or a drawing, is shown as a picture of the
page, which a screen reader cannot read.

A file that cannot be opened has one row, which says why.

An edit is refused with a message saying how to edit a copy. The command save
as .ff writes `name.ff` beside the file, its pictures in a folder
`name-pictures`, and never over a file that is there already.

## Install

In Sicompass, open store, then programs, and press Enter on install next to
word processor. The Store checks the release's signature before installing it,
and keeps it up to date.

To install a build of your own instead, copy `plugin.json`, the built `plugin`
program (`plugin.exe` on Windows) and `locales/` into a folder named
`wordprocessor` in the Sicompass plugins folder (`~/.config/sicompass/plugins/`
on Linux, `~/Library/Application Support/sicompass/plugins/` on macOS) and
restart Sicompass.

It asks for access to your files, because it reads and writes documents
wherever you walk to with it.

## Building from source

```bash
nix develop          # the toolchain
cargo test           # the word processor
cargo build --release
cp target/release/wordprocessor-plugin plugin
```

`./scripts/release-plugin.sh --dry-run` builds this computer's release, packs
it, and signs and verifies it with a throwaway key, the way a release is made.

The office files in `tests/fixtures/` were made by pandoc from `in.md`, and the
PDF by LibreOffice from `sample.docx`.

## Related repositories

- [sicompass](https://github.com/friendlyflow/sicompass), the application
- [sicompass-plugin-sdk](https://github.com/friendlyflow/sicompass-plugin-sdk),
  the SDK and the plugin kit, with the `.ff` format and the font lookup
- [spreadsheet-plugin-sicompass](https://github.com/friendlyflow/spreadsheet-plugin-sicompass),
  which works the same way, for spreadsheets

## Community

Join the conversation on
[Discord](https://discord.com/channels/1464152138753249313/1464152139231137894).

## License

#### Open source license

If you are creating an open source application under a license compatible with
the GNU GPL license v3, you may use this project under the terms of the GPLv3.
See [LICENSE](LICENSE). DejaVu Sans Mono, in `fonts/`, is under its own
license, `fonts/LICENSE-DejaVu.txt`.

## Contributing

Contributions are welcome. Whether it is code, documentation, or feedback, your
input helps make computing more accessible for everyone.
