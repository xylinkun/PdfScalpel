# Third-party notices

PdfScalpel itself is distributed under the GNU General Public License v3.0 only
(see `LICENSE`). Third-party components keep their own licenses:

## PDFium (`libs/pdfium.dll`)

- Component: PDFium, bundled in the prebuilt `pdfium-binaries` wheel from
  pypdfium2 5.10.1 (`pypdfium2_raw/pdfium.dll`, PDFium 151.0.7891).
- License: BSD-3-Clause — see
  [`third_party/pdfium/LICENSE.txt`](third_party/pdfium/LICENSE.txt).
- Project: https://pdfium.googlesource.com/pdfium/

## pdfium-binaries

- Component: the build/packaging scripts and notices distributed with the
  PDFium binaries above.
- License: MIT — see
  [`third_party/pdfium-binaries/LICENSE.txt`](third_party/pdfium-binaries/LICENSE.txt).
- Project: https://github.com/bblanchon/pdfium-binaries

## Rust dependencies

Crate dependencies are listed in `Cargo.lock`; each crate retains its own
license. Their full license metadata is available via `cargo metadata`.

