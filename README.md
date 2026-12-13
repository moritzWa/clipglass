<p align="center"><img src="assets/Clipglass.png" width="112" height="112" alt="Clipglass app icon"></p>

<h1 align="center">Clipglass</h1>

A keyboard-first clipboard history for macOS, built in Rust with native AppKit views. No webview, account, or cloud service.

![Clipglass history with link cards, favicons and source-app icons](docs/media/clipglass-history.png)

[Watch the earlier short demo](docs/media/clipglass-demo.mp4). The screenshots show
the current interface; the video shows an earlier build. All content is synthetic.

## What it does

- Keeps local history without an automatic expiry limit.
- Searches text, links, and text recognized inside screenshots with Apple Vision.
- Treats spaces and punctuation alike in search. Exact phrases rank first,
  followed by nearby words and loose prefixes, with original text ahead of OCR
  within each tier. Results show the matching passage with bold matches.
- Shows screenshot thumbnails, including screenshots copied as image files, selectable text, and native Quick Look document previews.
- Captures an existing image copied as an absolute file path, including temporary
  Quick Look share images. Image bytes are kept even if the original is deleted.
- Fetches cached link cards with a title, description and preview image. Search
  matches that metadata and the resolved URL, including shortened Maps links.
- Searches link titles and descriptions in copied text, too. A short page excerpt
  can find a clip when its text and metadata don't match. Page matches rank last.
- Shows website favicons for links and the source-app icon for plain text.
- Saves the active Chrome page URL and title alongside copied text. Both are
  searchable and selectable in the details. Capture runs in a background worker.
- Uses a larger, screen-fitting panel with more rows and a wider preview.
- Opens larger previews with Right Arrow. Pinch to zoom, scroll to pan, or use the Fit and zoom buttons.
- Autoplays local videos muted. In the larger preview, click Play/Pause or press Space, and click or drag the timeline dot to seek.
- Marks clips with X and pastes them in history order, oldest first.
- Flattens line breaks and whitespace in list previews so multiline clips are
  recognizable. Full previews and pasted text keep their original formatting.

## Screenshots

![Finding a short link by its fetched page title](docs/media/clipglass-link-search.png)

![Finding copied text by its Chrome source-page title, with the page URL in details](docs/media/clipglass-source-page.png)

The screenshots below use the current larger layout and generated clips.

| Search text inside screenshots | Preview code without losing indentation |
| --- | --- |
| ![OCR search finds a release code inside a screenshot](docs/media/clipglass-ocr-search.png) | ![Code preview with its original indentation](docs/media/clipglass-code.png) |

| Mark several clips for batch paste | Open a larger image preview |
| --- | --- |
| ![Three selected clips with unobstructed checkmarks](docs/media/clipglass-batch.png) | ![Expanded image preview with zoom controls](docs/media/clipglass-image-zoom.png) |

## Download and install

**[Download Clipglass for Apple Silicon](https://github.com/moritzWa/clipglass/releases/download/v0.1.0/Clipglass-0.1.0-macos-arm64.zip)** · [All releases](https://github.com/moritzWa/clipglass/releases)

Requires **macOS 26 or later** and an **Apple Silicon Mac** (M1 or newer).
No Rust, developer tools, account or subscription is needed for the download.
The v0.1.0 download predates the video controls, link cards and larger layout.
Build from source to use those features and Chrome source capture until the next release.

1. Download and unzip the archive.
2. Drag **Clipglass.app** into **Applications**, then open it.
3. Press **⌘⇧V** to open history, or use the menu-bar clipboard icon.
4. Enable **Clipglass** in **System Settings → Privacy & Security → Accessibility**
   for automatic paste. Without that grant, Enter copies the selected clip instead.

The app is Developer ID signed, notarized by Apple, and includes a stapled
notarization ticket. Checksums are on the release page. To start it at login,
add Clipglass in **System Settings → General → Login Items**.

Your history stays on your Mac. It is not encrypted; read the privacy notes below
before copying sensitive material. The app does not import another clipboard
manager's history automatically.

### Chrome source pages (source builds)

On your next text copy from Chrome, macOS may ask to let Clipglass control Chrome.
Allow it to save the source URL and title. If the prompt took a while, copy the
text again. Denying access does not stop normal clipboard history. You can change
access in **System Settings → Privacy & Security → Automation**.

Turn capture off in Clipglass Settings with **Capture source URLs from Chrome**.
Existing saved URLs remain. Capture supports Chrome, Chrome Beta and Chrome Canary,
skips incognito windows and non-web URLs, and reads no JavaScript or page contents.
It is best-effort: late reads and observed tab changes are discarded, but a tab
switch immediately around copying can still race. Re-copying identical text
replaces its source metadata rather than keeping the earlier page. Saved source
URLs and titles stay in the local history; Clipglass does not fetch those pages.

## Build from source

You need macOS 26 or later, Xcode Command Line Tools, Rust stable, and Python 3. The current build has been tested on Apple Silicon. Intel support has not been verified.

```sh
git clone https://github.com/moritzWa/clipglass.git clipglass
cd clipglass
cargo build --locked
rustup component add rust-docs
sh scripts/install.sh "$PWD/target/debug/clip"
```

The installer creates `/Applications/Clipglass.app` and a per-user launch agent. It requires write access to `/Applications`. The app starts hidden, starts at login, and restarts after an exit. Storage and bundle identifiers retain `Clip` for compatibility; an older `~/Applications/Clip.app` is preserved as a backup.

Enable **Clipglass** in **System Settings → Privacy & Security → Accessibility** for automatic paste. Without that permission, Enter still copies the selected text or first media payload to the clipboard.

Read the [installation and troubleshooting guide](docs/INSTALL.md) for prerequisites, stopping the service, and removing it without deleting history.

## Keyboard controls

Fresh installations use **⌘⇧V** for clipboard history and **⌃⌘V** for images.
The image shortcut opens Images directly and focuses search, keeping an open
query. The history shortcut switches Images back to All Types without closing
the panel; pressing it again in All Types closes the panel. Global shortcuts can
replace app-specific actions, such as plain-text paste, so choose combinations
that suit your workflow.

Open **Settings…** from the menu-bar clipboard icon, or press **⌘,** while
Clipglass is focused. Click a shortcut and press a new combination with Command
or Control. Changes apply immediately and persist across restarts. Escape
cancels recording. Duplicate or unavailable shortcuts are rejected without
replacing the previous bindings. **Restore Defaults** applies the defaults above.

Turn off **Show menu-bar icon** in Settings to hide the icon immediately and
across restarts. Your global shortcuts and focused-app **⌘,** still work.

Existing installations keep their previous shortcuts: the internal
Command+Shift+physical W chord and Cmd+period. Keyboard-layout remappers still
apply. Settings shows the combination that actually reaches the app.

| Key | Action |
| --- | --- |
| Type | Search history |
| ↑ / ↓ | Browse results |
| X while browsing | Mark or unmark a clip |
| → | Open a larger preview |
| Space in a larger video preview | Play or pause |
| ← | Return to search |
| Enter | Paste the current clip, or all marked clips |
| Escape | Leave the preview, clear marks, or hide the panel |
| ⌘, | Open Settings while Clipglass is focused |

X still types normally in the search field. Press Left or click the search field to edit a query; Up/Down returns to list browsing.

Closing the panel clears the search, so reopening starts with recent clips.
Returning from a large preview keeps the current query.

Images uses a six-column, five-row thumbnail grid. Down moves down each column,
then to the top of the next; past the last tile it advances to the next page.
Left/Right move between columns. Scroll or Page Up/Down to change pages, including
older images beyond the initial results. Space opens the selected image's full
preview, Escape returns to the grid, and Return pastes. Click to select or
double-click to paste. Type to search OCR and filenames. A new copy does not
move your selection while browsing; reopening refreshes the grid at the start.
The footer shows the selected image's name and source app rather than shortcut
hints. Pasting moves the original clip to the front without making a duplicate
or changing its source app and original copy date.

New image-file copies retain a private fallback with the original filename if
an app deletes its temporary attachment. Older Beeper and CleanShot draft paths
can resolve to an exact timestamped screenshot still in your Shots folder.

Marked clips stay selected across searches and filters. Adjacent text and link clips are joined with a newline. Images and files are pasted as separate native payloads. Switching apps, changing the clipboard, or reopening Clipglass cancels the remaining media queue.

## Local data and privacy

History is stored in `~/Library/Application Support/Clip/`. Text and link metadata
live in SQLite; images are separate files. Screenshot OCR runs on your Mac.
Preview images, favicons and app icons are cached in `link-cache/` with a 128 MB
disk budget. Decoded thumbnails and preview images use bounded memory caches.

**History is not encrypted. Password-manager exclusions are incomplete.** Tokens, passwords, or other sensitive content copied from a browser or terminal can be saved in history. Do not treat this development build as a secret store.

Link previews fetch public HTTP(S) pages and their metadata images without
browser cookies, credentials, JavaScript or a webview. If a page icon fails,
Google's favicon service receives the hostname only, not the clipboard URL.
Private/local network targets are not fetched. Existing links are filled in
on a background worker, with the selected link prioritized. Successful metadata
is kept for 30 days; failed requests wait a day before retrying. Cached previews
and metadata search work offline. Pasting always uses the original copied URL.

The same worker fetches up to three explicit HTTPS links in newly copied or
re-copied text. It skips links with query strings and doesn't fetch their images.
It doesn't scan older text clips for links. For both standalone and embedded
links, the worker indexes up to 2,000 characters of headings and main text.
It skips common navigation, footers, and scripts. Pages that need JavaScript
may not have an excerpt. Search never makes a network request.

The app has no account, sync or analytics service. Document previews use macOS
Quick Look and installed preview extensions.

## Current limits

- Rich-format clipboard preservation and capture of multiple files at once are not verified.
- All Types uses a cached recent list. The Images grid supports paging.
- Type filters search the database before limiting results. Images includes
  image files as well as copied image payloads.
- Capture, SQLite search, and large-file writes can still block the main thread.
  Link requests, HTML parsing, preview decoding and app-icon lookup run on
  background workers.
- Some sites hide metadata behind sign-in or JavaScript, or reject preview
  requests. Those links retain their URL and a generic fallback. An uninstalled
  or unrecognized source app also gets a generic icon.
- Mixed/media batches use a 250 ms gap. The destination must accept each type and process pastes within that interval.
- An in-app permissions screen and automatic app updates are not implemented.
  Download a newer release and replace the app to update; local history remains.

## Development

```sh
cargo test --locked
cargo run --locked -- search "example"
```

The search command prints a hit count, not clipboard contents. Search uses token prefixes rather than arbitrary substrings.

GUI checks use synthetic history in an isolated macOS VM. Do not copy personal clipboard databases into a shared test machine. See [testing and measured query timings](docs/TESTING.md).

## License

[MIT](LICENSE). Contributions are welcome; see [CONTRIBUTING.md](CONTRIBUTING.md).
