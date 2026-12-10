//! Shared static assets compiled into the web tools.
//!
//! Nothing here reaches the network at run time: the stylesheet, the shared UI script, and the
//! vendored htmx build are embedded via `include_str!` so every tool works offline as a single
//! executable.

/// Shared stylesheet for the web tools (`text/css; charset=utf-8`).
pub const STYLE_CSS: &str = include_str!("../static/style.css");

/// Shared client-side helper script (`text/javascript; charset=utf-8`).
///
/// Handles htmx error toasts, select-all checkboxes, shift-click range selection, and preserving
/// the current page offset across filter-bar updates. Exposes `window.smUi = { toast, shorten }`
/// for product-specific scripts loaded beside it.
pub const UI_JS: &str = include_str!("../static/ui.js");

/// Vendored htmx 2.0.4 minified script (`text/javascript; charset=utf-8`).
pub const HTMX_JS: &str = include_str!("../static/htmx.min.js");

/// License text for the vendored htmx distribution (`text/plain; charset=utf-8`).
pub const HTMX_LICENSE: &str = include_str!("../static/htmx-LICENSE.txt");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_assets_are_non_empty() {
        assert!(!STYLE_CSS.is_empty());
        assert!(!UI_JS.is_empty());
        assert!(!HTMX_JS.is_empty());
        assert!(HTMX_LICENSE.contains("Zero-Clause BSD"));
    }

    #[test]
    fn ui_js_includes_rows_changed_and_exports_toast_helper() {
        assert!(UI_JS.contains("rows-changed"));
        assert!(UI_JS.contains("window.smUi"));
    }
}
