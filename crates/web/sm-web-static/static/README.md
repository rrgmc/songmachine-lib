# Embedded static assets

Compiled into the binary via `include_str!` in `src/lib.rs` and served at `/static/` by each web
tool. Nothing here reaches the network at run time, so the tools work offline.

| File | What it is | License |
|---|---|---|
| `htmx.min.js` | [htmx](https://htmx.org) **2.0.4**, unmodified | Zero-Clause BSD, verbatim in `htmx-LICENSE.txt` |
| `style.css` | Shared stylesheet for the package builders | Same as the repository |
| `ui.js` | Shared script (error toasts, select-all, shift-click range, page preservation) | Same as the repository |

To update htmx, replace the file and its license together and update the version above:

```sh
curl -sSL -o htmx.min.js https://unpkg.com/htmx.org@<version>/dist/htmx.min.js
curl -sSL -o htmx-LICENSE.txt https://raw.githubusercontent.com/bigskysoftware/htmx/v<version>/LICENSE
```
