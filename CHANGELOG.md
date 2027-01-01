# Changelog

## Unreleased

- The first row of a document, and of each list in it, is its meta now (it was called header). It is hidden until you press `m`, and `m` hides it again, also from inside it. The page size, the fonts and the margins are in there.
- In the file that first node is called `meta` too. A document from before opens with the default settings and a paragraph that says header. Open it in the text editor and rename its first row to meta.
- PDF files are in the list too, and open read-only like Word and OpenOffice files: Right shows their text as paragraphs, headings and lists, and a page with no text, such as a scan, as a picture. `d` shows its pages as they look. Save as .ff writes a copy to edit.
- Word and OpenOffice files are laid out as they are: tables with their columns, merged cells and colours, text boxes where they stand, page headers and footers with the page's number, numbered headings in the document's own size and colour, lists that go on from a number, and footnotes at the end. Text boxes, headers, footers and footnotes were left out before, and a table was a row of loose paragraphs.
- A table is a row in the list for each of its rows, its cells side by side. Right goes into a row, to its cells. Save as HTML writes it as a table.
- The meta of a document can say how each style looks, the margins above and below, and where the page's number is.
- A font that is not installed is replaced by one of the same kind, instead of by the app's own font.
- A file that cannot be opened says why when you go into it. It showed the folder again.
- `d` where there is no page goes back to the list. It said that a newer sicompass was needed, and Escape did not leave it.

## 0.1.0

- A word processor for sicompass. It walks your folders like the spreadsheet, from the word processor path setting (your home folder at first), and lists folders and documents: `.ff`, `.docx` and `.odt`.
- Ctrl+A or Ctrl+I and a name make `name.ff` with a header and an empty paragraph. A name ending in a colon makes a folder. `i` renames, Ctrl+D moves to the trash, and Ctrl+Z brings it back.
- Right opens a document: its header, then a row per paragraph, shown in its style. A list's items are its children. `i` edits a paragraph, Ctrl+A and Ctrl+I add one, Ctrl+D deletes it, and Ctrl+Z undoes.
- You type plain text, never tags. Ctrl+: in Insert mode lists what to do with the highlighted text: bold, italic, underline, highlight, red, blue, green, remove formatting, and link when the text is an address. It is done at once. With nothing highlighted, it lists the pictures to put in after the paragraph.
- Commands set a paragraph's style (normal text, title, heading 1 to 3, small text, quote), its alignment, a bulleted or numbered list, a picture's size and a page break.
- The header holds the page size, orientation, margin, font, heading font, font size and line height. The fonts are picked from a list of the computer's own, with a font of the same widths standing in for one that is not installed.
- `d` shows the page as it prints. Save as PDF and save as HTML write the document beside it.
- Word and OpenOffice files open read-only, and save as .ff writes a copy beside them.
- Needs sicompass 0.2.13 (protocol 1.8).
