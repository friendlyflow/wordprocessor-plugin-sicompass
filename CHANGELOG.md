# Changelog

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
