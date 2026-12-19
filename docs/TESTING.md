# Testing

## Copies while history is open

`scripts/copy-follow-e2e.swift` drives the native app and paste receiver in the
muted macOS VM. Use an isolated HOME with history set to Command+Shift+keycode
13, grant the harness Accessibility, and pass the app PID and receiver log.
It uses TRex 2.0.0's native clear/writeObjects transaction. The untouched All
view must show the new text and Return must deliver its exact bytes, including
newlines. A copy immediately before Return is covered too. Navigation (even
back to row zero), expanded previews, marks and searches must stay pinned.
The existing image-grid harness covers background-copy selection stability.
The regression failed on the previous app with the old preview still selected
while the pasteboard already contained `Paused\n3`. The fixed app passed the
native receiver checks. Real TRex 2.0.0 also captured the Information label from
the open panel: the preview followed the OCR result and Return delivered
`Information`, not the previous clip, to the receiver.

The stale-panel regression is distinct from OCR latency. TRex may still be
recognizing a capture when Return is pressed. Clipglass can follow a result
only after TRex actually writes it to the pasteboard.

## Native image grid

The December 13 follow-up passed native VM checks for filename/app footer text,
Images-to-All and All-to-Images shortcuts with the query preserved, and promoting
an actually pasted image to the front without duplicating it. Unit checks cover
original source/copy-date retention, unchanged copy count, immediate recency and
persistence after reopening the database. Use the harness's `--refinements` mode
with the native receiver and a fresh paste log.

The affected Beeper screenshot was also tested in the VM. `image-recovery-qa`
uses its real PNG bytes in a private fixture: one legacy draft path resolves to
the exact timestamped file in Shots, and a new file-only copy retains its bytes
after deleting the source. Both paths decode through ImageIO. The harness's
`--recovery` mode then renders both entries, pastes each to the native receiver,
and verifies recency promotion. No private screenshot is checked into the repo.

The December 12 macOS 26 VM run used an isolated HOME and 243 generated PNG
files, including portrait and landscape images. The real app rendered six
columns and five rows, decoded thumbnails on its background worker, and received
native keyboard, wheel and mouse events. Nothing used the user's clipboard.

`scripts/image-grid-e2e.swift` verifies column-first navigation, page boundaries,
the partial ninth page beyond 200 results, filename search, no-match clearing,
Space preview, Escape return, direct Images shortcut, click selection and copy
without a selection jump. Its `--paste` mode tests wheel paging and actual file
and PNG pastes into `paste-receiver-qa`, checks unchanged PNG bytes, and verifies
the next opening starts at the first image. `--doubleclick` tests mouse pasting.
The VM had its own Accessibility grant; no host permissions or Karabiner rules
were changed.

Build `image-grid-qa` to seed a fresh, isolated history from `grid-001.png`
through `grid-243.png`. Both QA programs require `CLIP_VM_TEST=1`. The native
harness uses keycode 15 + Command for Images, matching the saved ADNW Cmd+period
binding, and takes the app PID and fixture directory. Compile it with `swiftc`
inside the VM. Run its normal mode once per fresh history, then its paste and
double-click modes with the native receiver active and its log path as the last
argument.

The December 18 follow-up checks that the Images search field reads "Search text
inside images", that a typed query adds `Text matches for "<query>"` and the
highlighted matching snippet to the footer, and that an empty result says no
images contain the query. Image searches list newest matches first. Run `--paste`
after the normal mode on the same history, since it needs the PNG that mode copies.

Warm image queries in this fixture had p95 0.20 ms for 60 rows, 0.42 ms for 210,
and 0.61 ms for all 243. These are database timings, not UI latency. Rendering
uses only 30 buttons; its separate cache holds at most 90 thumbnails at 384 px.

## Unit checks

```sh
cargo test --locked
```

Search regressions compare `reason pro`, `reason-pro`, Unicode dashes and other
punctuation. They verify phrase/near/prefix ranking, original-text preference
over a newer OCR screenshot, no duplicate or missing results across tier limits,
type-filter-before-limit, matching excerpts, UTF-16 highlight ranges and unchanged
paste payloads. Search uses disjoint FTS5 passes in rowid order, not a sort over
every broad match. Excerpts are generated only for returned rows in the same
MATCH cursor. No embeddings, network calls or schema rebuilds are required.

Link search tests cover embedded URL limits, query-string exclusion, main-text
extraction, duplicate suppression, ranking, type filters, and unchanged paste
content. Page excerpts use a separate FTS5 index so a body-only hit never
outranks a copied-text or metadata hit.
The Images filter skips page excerpts and still searches OCR and filenames.

Set `CLIP_BENCH_LINK_DB` to a local Clipglass history database when running the
ignored `benchmark_100k_synthetic_entries` test to include copied link URLs and
their cached metadata. The benchmark opens that database read-only, uses a
temporary fixture, and reports counts and timings only. It makes no requests.
Set `CLIP_BENCH_ALL_PAGES=1` to give all 100,000 synthetic clips a 2,000-character
page excerpt. The Images filter returned no hits in 0.12 ms at p95 for a phrase
present in all those pages and absent from the image index.

One local debug run used 424 copied link entries and 100,000 synthetic clips,
including 20,000 with metadata and page excerpts. At p95, metadata queries took
0.7 ms, page phrases 3.3 ms, and page prefixes 6.6 ms. A broad proximity query
took 24.5 ms. These timings include search and snippets, not UI rendering.

Before page indexing, two explicit 100k-entry debug runs measured p95 of 1.2 to 1.9 ms for
common terms, 1.2 to 2.7 ms for phrases, 1.1 to 2.3 ms for hyphenated phrases,
11.3 to 19.4 ms for broad prefix fallback and 34.4 to 53.9 ms for a deliberately
broad proximity query. Empty/missing searches stayed below 0.6 ms. These are
storage/search/excerpt timings, not UI frame timings. Composed and decomposed
accents, including macOS filenames, have separate regression coverage.

The suite covers whitespace preservation, readable list titles for old imports,
deduplication, transaction rollback, OCR indexing, safe FTS queries, copy-order
selection, zoom geometry, video-file detection, and scrubber bounds. The
100,000-entry benchmark is ignored by default. Source-page regressions cover
searchable URL/title metadata, unchanged payload and ordering, stale copy-token
rejection and source removal after a non-browser re-copy. Native reader tests
cover expiry, exact browser allowlisting, URL validation and Apple Event ABI.

Native capture regressions use unique pasteboards, never the general clipboard.
The native pasteboard tests share a lock to prevent concurrent AppKit calls
from mixing their synthetic payloads.
Two consecutive plain-text `file://` URLs must both be captured unchanged,
including percent escapes, without repeat captures on polling. The test failed
before the fix. A native file copy with a duplicate text URL must still produce
only the native file representation, not an extra text entry.

A synthetic uppercase `.JPG` copied as a plain absolute path must produce image
data, not a text row. The same path with a native file representation must not
duplicate the row. Spaces and percent signs round-trip in the file URL, repeated
polls do not recapture it, and the captured TIFF still decodes after the source
file is deleted. Missing files, invalid images, multiline text and relative paths
remain text. The path-only regression fails with the capture fix removed.

## Native checks

Native UI checks ran in an isolated macOS 26 VM with synthetic history and audio
muted. No private clipboard database was moved into the VM.

Chrome source capture was checked with a real Chrome copy from a local synthetic
page. Its URL and title appeared in details, survived an app restart, and found
the clip through a title-only search. Re-copying the same sentence after a
same-tab navigation replaced the origin without changing the sentence. Denied
Automation access and an incognito copy still saved the text but left its origin
empty. These checks used the final reader, with no JavaScript-based URL capture.
Chrome must be launched through Launch Services for a verifiable launch date;
direct launchd test launches are intentionally skipped rather than weakening
the PID-reuse guard.

- Vision recognized text in a generated image and search found it.
- Quick Look rendered a text document with autoplay disabled.
- A redirected synthetic cafe link produced a native image/title/description
  card and a favicon. Searching `blue bottle` found its opaque short URL through
  the metadata index. Right/Escape kept the query. The same card and search
  still worked after restarting the process with the HTTP fixture server stopped.
- A real TextEdit copy in the VM recorded its app name and exact bundle path.
  Text rows used its app icon, while links used their website favicon.
- A separate, data-only check of a public Maps short link resolved its place
  title, image and favicon, then found it by `blue bottle` without changing
  the copied URL. No personal history database was used for this check.
- Local MP4 video autoplayed muted in the compact preview. Right Arrow kept
  the playback position in the larger view. Space and the play/pause button
  toggled playback, and clicking or dragging the timeline changed position.
  The real mouse drag left the panel in place, rather than moving its window.
  Left/Escape returned to the compact view without clearing the query.
- The VM-only `video-preview-qa` example exercised the production video view
  with a generated 20-second MP4: autoplay, expansion continuity, play/pause,
  click seek, paused seek, drag seek, resuming after a playing scrub, seek
  bounds, replay after the end, and unloading the player.
- Image previews enlarged, zoomed, panned, and returned to the compact list.
- Synthetic magnification events exercised the production pinch handler, zoom
  limits, Fit reset, and smart zoom. Physical trackpad hardware was not exercised.
- X marked and unmarked clips without intercepting X while editing a query.
- Selected text pasted oldest-copy first, retaining exact whitespace.
- A native receiver received text, file URL, and image payloads in copy order.
- Reopening the panel cancelled the remaining media queue.
- The thumbnail worker delivered a 64×40 thumbnail and reused the cache.
- Image files receive thumbnails too, including uppercase `.PNG` filenames.
  A synthetic image copied as a file showed its thumbnail in the native list.
  A store regression test covers PNG, JPEG, HEIC, and non-image file paths, and
  checks that file previews retain their native file-paste type.
- List previews flatten whitespace across lines, including old clips whose
  stored title contains only the first line. A template regression verifies
  that later prompts appear while the stored and batch-pasted text stay verbatim.
  A paste receiver
  confirmed that the original spaces, newlines, and indentation remained intact.
- The packaged app launched hidden and launchd restarted it after termination.
- Closing a `blabla` search with the global hotkey and reopening showed an empty
  search and recent clips. Escape dismissal reset the search too. Right/Left
  preview navigation retained the query instead of clearing it.
- Chrome's native Copy Image command on a generated JPEG saved an image before
  any paste. Cmd+. opened Images and a second Cmd+. returned to All Types.
- The VM-only `clipboard-qa` example uses a unique native pasteboard: advertised
  PNG data was fulfilled after eight empty reads without changing changeCount,
  and captured without a paste. A JPEG-only clipboard normalized to a decodable
  TIFF. Retry state is bounded and partial text is not captured repeatedly.
- A database regression test puts an image file behind 220 text entries and
  checks that Images finds it both with and without a query. This covers type
  filtering before the result limit rather than filtering only a cached page.
- Layout tests cover 30pt rows, a 420pt list and a 1000×650pt default panel,
  capped to the available screen. Titles use 13pt text. The larger layout was
  checked visually in the macOS VM, including its small-screen cap.
- Cmd+, opened the native Settings window from the focused history panel.
  A recorded Cmd+Shift+K binding took effect immediately and appeared after a
  process restart. Duplicate history/image bindings were rejected without a
  settings-file change. Escape and closing the window cancelled recording and
  restored active shortcuts. Restore Defaults wrote Cmd+Shift+V / Ctrl+Cmd+V;
  both opened the expected history/image views. The menu-bar icon also opened
  Settings. Migration retained the earlier Cmd+Shift+physical W and Cmd+period
  bindings before any explicit change.

The `image-zoom-qa`, `video-preview-qa`, `paste-receiver-qa`, and `thumbnail-qa` examples are for VM-only
checks. They require `CLIP_VM_TEST=1`. The fixture seeder refuses to seed the
current user's actual home directory.

[Full video preview with its timeline](media/clipglass-video.png), captured with
a generated test pattern and no personal data.

## Storage-query measurements

After adding link metadata and source-app paths, a fresh debug-build run with
100,000 synthetic entries and 40 samples per operation measured:

| Operation | p95 |
| --- | ---: |
| Recent 80 | 0.33 ms |
| Rare search | 1.34 ms |
| Common search | 7.41 ms |
| No matches | 0.43 ms |

These are warm database timings, not end-to-end UI latency. Network fetches,
HTML parsing, icon lookup and preview-image decoding run on background workers.
The `link-metadata-qa` data-only example takes a URL and expected search term;
run it with `CLIP_VM_TEST=1` and a synthetic HOME, never the real history.

### Earlier baseline

An isolated debug-build run used 100,000 synthetic entries and 40 samples per
operation. These are warm SQLite query timings, not UI latency or a comparison
against another clipboard manager.

| Operation | p95 |
| --- | ---: |
| Recent 80 | 0.21 ms |
| Rare search | 0.67 ms |
| Common search | 7.08 ms |
| No matches | 0.11 ms |

```sh
cargo test benchmark_100k -- --ignored --nocapture
```

Hardware, filesystem state, query contents, and cold caches affect results.
