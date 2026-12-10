//! Non-Windows platforms: no COM apartment to join.

pub(super) fn initialize() -> bool {
    false
}

pub(super) fn uninitialize() {}
