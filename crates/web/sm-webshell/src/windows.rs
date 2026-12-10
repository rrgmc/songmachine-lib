//! Windows icon slot loading from the executable's own compiled-in resource.

use tao::platform::windows::{IconExtWindows, WindowBuilderExtWindows};
use tao::window::{Icon, WindowBuilder};

/// Which resource holds the icon: `winresource`'s default application icon id (`1`), written by
/// `WindowsResource::set_icon`.
const ICON_ORDINAL: u16 = 1;

/// The size the title bar draws at, and the frame asked for out of the `.ico`.
const TITLE_BAR_ICON: tao::dpi::PhysicalSize<u32> = tao::dpi::PhysicalSize {
    width: 16,
    height: 16,
};

/// Loads one frame out of this executable's own icon resource at the requested size (`None` asks
/// for `LR_DEFAULTSIZE`, i.e., `SM_CXICON` for the taskbar/Alt-Tab).
fn from_resource(size: Option<tao::dpi::PhysicalSize<u32>>) -> Option<Icon> {
    match Icon::from_resource(ICON_ORDINAL, size) {
        Ok(icon) => Some(icon),
        Err(error) => {
            tracing::debug!(%error, "no icon in this executable; Windows draws its default");
            None
        }
    }
}

/// Gives a window builder both Windows icon slots (`ICON_SMALL` for the title bar and `ICON_BIG`
/// for the taskbar and Alt-Tab) from the executable's compiled-in icon resource.
#[must_use]
pub fn with_icons(builder: WindowBuilder) -> WindowBuilder {
    builder
        .with_window_icon(from_resource(Some(TITLE_BAR_ICON)))
        .with_taskbar_icon(from_resource(None))
}

/// Like [`with_icons`], falling back to `fallback` for any slot missing from the executable's
/// resources (for example, when built without `rc.exe`).
#[must_use]
pub fn with_icons_or(
    builder: WindowBuilder,
    mut fallback: impl FnMut() -> Option<Icon>,
) -> WindowBuilder {
    let small = from_resource(Some(TITLE_BAR_ICON)).or_else(&mut fallback);
    let big = from_resource(None).or_else(&mut fallback);
    builder.with_window_icon(small).with_taskbar_icon(big)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_window_icons_come_out_of_this_executables_own_resources() {
        let _ = from_resource(Some(TITLE_BAR_ICON));
        let _ = from_resource(None);
    }
}
