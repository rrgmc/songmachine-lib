//! Single-line editable text input state, caret blink timing, keyboard editing, and
//! `SDL_StartTextInput` synchronization.
//!
//! Applications own [`TextInput`] and pass it to [`crate::Layer::text_field`] when laying out a
//! frame. [`TextInputHost`] bridges [`TextInput::wants_text_input`] with SDL's system text input
//! lifecycle, including detecting when the OS dismisses the on-screen keyboard.

use std::time::Duration;

use sdl3::keyboard::{Keycode, Mod, TextInputUtil};
use sdl3::video::Window;
use sm_text::Text;

/// Half-period of the caret blink cycle (visible for this long, then hidden for this long).
pub const CARET_BLINK_PERIOD: Duration = Duration::from_millis(530);

/// Outcome of passing a key press to [`TextInput::handle_key`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextInputEvent {
    /// The text buffer changed.
    Changed,
    /// Only the cursor position changed.
    Moved,
    /// Enter / Return was pressed.
    Submitted,
    /// Escape was pressed.
    Cancelled,
    /// The key was not handled by the text input.
    Ignored,
}

/// Editable single-line UTF-8 text buffer with cursor, blink timer, and active state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextInput {
    text: String,
    /// Byte index into `text`, always on a UTF-8 character boundary.
    cursor: usize,
    /// Whether this field currently accepts text input (and requests the OS keyboard).
    active: bool,
    /// Elapsed time since the last edit, cursor move, or activation.
    blink_elapsed: Duration,
    /// Optional upper bound on character count.
    max_chars: Option<usize>,
}

impl Default for TextInput {
    fn default() -> Self {
        Self::new()
    }
}

impl TextInput {
    /// Creates an empty, inactive text input.
    #[must_use]
    pub fn new() -> Self {
        Self {
            text: String::new(),
            cursor: 0,
            active: false,
            blink_elapsed: Duration::ZERO,
            max_chars: None,
        }
    }

    /// Creates an inactive text input pre-filled with `text` and the cursor at the end.
    #[must_use]
    pub fn with_text(text: impl Into<String>) -> Self {
        let text = sanitize_single_line(&text.into());
        let cursor = text.len();
        Self {
            text,
            cursor,
            active: false,
            blink_elapsed: Duration::ZERO,
            max_chars: None,
        }
    }

    /// Limits the buffer to at most `max` Unicode scalar values.
    #[must_use]
    pub fn with_max_chars(mut self, max: usize) -> Self {
        self.max_chars = Some(max);
        self.truncate_to_max();
        self
    }

    /// Current text contents.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Whether the buffer is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Current cursor byte offset in [`TextInput::text`], always on a UTF-8 char boundary.
    #[must_use]
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Replaces the text contents, moving the cursor to the end and resetting the blink timer.
    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = sanitize_single_line(&text.into());
        self.truncate_to_max();
        self.cursor = self.text.len();
        self.reset_blink();
    }

    /// Empties the buffer and moves the cursor to `0`. Returns whether anything was cleared.
    pub fn clear(&mut self) -> bool {
        if self.text.is_empty() {
            return false;
        }
        self.text.clear();
        self.cursor = 0;
        self.reset_blink();
        true
    }

    /// Whether this text input is currently active (focused for typing).
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Whether the application should keep `SDL_StartTextInput` active for this field.
    #[must_use]
    pub fn wants_text_input(&self) -> bool {
        self.active
    }

    /// Activates the field for typing and resets the caret blink timer. Returns whether the active
    /// state changed.
    pub fn activate(&mut self) -> bool {
        self.reset_blink();
        if self.active {
            return false;
        }
        self.active = true;
        true
    }

    /// Deactivates the field. Returns whether the active state changed.
    pub fn deactivate(&mut self) -> bool {
        if !self.active {
            return false;
        }
        self.active = false;
        true
    }

    /// Called when the operating system dismisses its on-screen keyboard (for example, Android
    /// Back or iOS hide key), so the field does not immediately re-open it on the next frame.
    pub fn on_system_stopped(&mut self) -> bool {
        self.deactivate()
    }

    /// Resets the blink cycle so the caret is immediately visible.
    pub fn reset_blink(&mut self) {
        self.blink_elapsed = Duration::ZERO;
    }

    /// Whether the caret should be drawn right now (`false` when inactive).
    #[must_use]
    pub fn caret_visible(&self) -> bool {
        if !self.active {
            return false;
        }
        let period = CARET_BLINK_PERIOD.as_nanos();
        (self.blink_elapsed.as_nanos() / period).is_multiple_of(2)
    }

    /// Advances the blink timer by `dt`. Returns `true` if [`TextInput::caret_visible`] changed,
    /// signaling that the frame should be redrawn.
    pub fn advance_blink(&mut self, dt: Duration) -> bool {
        if !self.active || dt.is_zero() {
            return false;
        }
        let before = self.caret_visible();
        let cycle = CARET_BLINK_PERIOD * 2;
        self.blink_elapsed = Duration::from_nanos(
            ((self.blink_elapsed.as_nanos() + dt.as_nanos()) % cycle.as_nanos()) as u64,
        );
        self.caret_visible() != before
    }

    /// Time remaining until the caret next flips visibility, or `None` when inactive.
    ///
    /// Applications with on-demand rendering can pass this to their event wait timeout so the
    /// screen stays idle between blinks.
    #[must_use]
    pub fn next_blink_in(&self) -> Option<Duration> {
        if !self.active {
            return None;
        }
        let period = CARET_BLINK_PERIOD.as_nanos();
        let into = self.blink_elapsed.as_nanos() % period;
        Some(Duration::from_nanos((period - into) as u64))
    }

    /// Inserts `s` at the cursor (stripping line breaks), advancing the cursor. Returns whether
    /// the buffer changed.
    pub fn insert(&mut self, s: &str) -> bool {
        let clean = sanitize_single_line(s);
        if clean.is_empty() {
            return false;
        }
        let to_insert: String = match self.max_chars {
            Some(max) => {
                let current = self.text.chars().count();
                let room = max.saturating_sub(current);
                if room == 0 {
                    return false;
                }
                clean.chars().take(room).collect()
            }
            None => clean,
        };
        if to_insert.is_empty() {
            return false;
        }
        self.text.insert_str(self.cursor, &to_insert);
        self.cursor += to_insert.len();
        self.reset_blink();
        true
    }

    /// Deletes the character immediately before the cursor. Returns whether the buffer changed.
    pub fn backspace(&mut self) -> bool {
        if self.cursor == 0 {
            return false;
        }
        let prev = self.prev_char_boundary(self.cursor);
        self.text.drain(prev..self.cursor);
        self.cursor = prev;
        self.reset_blink();
        true
    }

    /// Deletes the character immediately after the cursor. Returns whether the buffer changed.
    pub fn delete(&mut self) -> bool {
        if self.cursor >= self.text.len() {
            return false;
        }
        let next = self.next_char_boundary(self.cursor);
        self.text.drain(self.cursor..next);
        self.reset_blink();
        true
    }

    /// Deletes from the start of the previous word to the cursor (Ctrl+Backspace). Returns whether
    /// the buffer changed.
    pub fn delete_word_backward(&mut self) -> bool {
        let target = self.prev_word_boundary(self.cursor);
        if target == self.cursor {
            return false;
        }
        self.text.drain(target..self.cursor);
        self.cursor = target;
        self.reset_blink();
        true
    }

    /// Moves the cursor one character to the left. Returns whether the cursor moved.
    pub fn move_left(&mut self) -> bool {
        if self.cursor == 0 {
            return false;
        }
        self.cursor = self.prev_char_boundary(self.cursor);
        self.reset_blink();
        true
    }

    /// Moves the cursor one character to the right. Returns whether the cursor moved.
    pub fn move_right(&mut self) -> bool {
        if self.cursor >= self.text.len() {
            return false;
        }
        self.cursor = self.next_char_boundary(self.cursor);
        self.reset_blink();
        true
    }

    /// Moves the cursor to the start of the previous word (Ctrl+Left). Returns whether it moved.
    pub fn move_word_left(&mut self) -> bool {
        let target = self.prev_word_boundary(self.cursor);
        if target == self.cursor {
            return false;
        }
        self.cursor = target;
        self.reset_blink();
        true
    }

    /// Moves the cursor past the next word (Ctrl+Right). Returns whether it moved.
    pub fn move_word_right(&mut self) -> bool {
        let target = self.next_word_boundary(self.cursor);
        if target == self.cursor {
            return false;
        }
        self.cursor = target;
        self.reset_blink();
        true
    }

    /// Moves the cursor to the start of the buffer. Returns whether it moved.
    pub fn move_home(&mut self) -> bool {
        if self.cursor == 0 {
            return false;
        }
        self.cursor = 0;
        self.reset_blink();
        true
    }

    /// Moves the cursor to the end of the buffer. Returns whether it moved.
    pub fn move_end(&mut self) -> bool {
        if self.cursor == self.text.len() {
            return false;
        }
        self.cursor = self.text.len();
        self.reset_blink();
        true
    }

    /// Places the cursor at the character boundary closest to `x_offset` pixels from the start of
    /// the text measured in `font`. Returns whether the cursor moved.
    pub fn set_cursor_at_x(&mut self, font: &Text, x_offset: f32) -> bool {
        let target = if x_offset <= 0.0 || self.text.is_empty() {
            0
        } else {
            let mut best_idx = 0;
            let mut best_dist = x_offset.abs();
            for (idx, ch) in self.text.char_indices() {
                let end = idx + ch.len_utf8();
                let w = font.width(&self.text[..end]);
                let dist = (w - x_offset).abs();
                if dist < best_dist {
                    best_dist = dist;
                    best_idx = end;
                }
            }
            best_idx
        };
        if target == self.cursor {
            self.reset_blink();
            return false;
        }
        self.cursor = target;
        self.reset_blink();
        true
    }

    /// Handles standard editing keys (Backspace, Delete, Left, Right, Home, End, Return, Escape),
    /// including Ctrl+Backspace and Ctrl+Left/Right.
    pub fn handle_key(&mut self, key: Keycode, keymod: Mod) -> TextInputEvent {
        let ctrl = keymod.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD);
        match key {
            Keycode::Backspace => {
                let changed = if ctrl {
                    self.delete_word_backward()
                } else {
                    self.backspace()
                };
                if changed {
                    TextInputEvent::Changed
                } else {
                    TextInputEvent::Moved
                }
            }
            Keycode::Delete => {
                if self.delete() {
                    TextInputEvent::Changed
                } else {
                    TextInputEvent::Moved
                }
            }
            Keycode::Left => {
                let moved = if ctrl {
                    self.move_word_left()
                } else {
                    self.move_left()
                };
                if moved {
                    TextInputEvent::Moved
                } else {
                    TextInputEvent::Ignored
                }
            }
            Keycode::Right => {
                let moved = if ctrl {
                    self.move_word_right()
                } else {
                    self.move_right()
                };
                if moved {
                    TextInputEvent::Moved
                } else {
                    TextInputEvent::Ignored
                }
            }
            Keycode::Home => {
                if self.move_home() {
                    TextInputEvent::Moved
                } else {
                    TextInputEvent::Ignored
                }
            }
            Keycode::End => {
                if self.move_end() {
                    TextInputEvent::Moved
                } else {
                    TextInputEvent::Ignored
                }
            }
            Keycode::Return | Keycode::KpEnter => TextInputEvent::Submitted,
            Keycode::Escape => TextInputEvent::Cancelled,
            _ => TextInputEvent::Ignored,
        }
    }

    fn truncate_to_max(&mut self) {
        if let Some(max) = self.max_chars
            && let Some((idx, _)) = self.text.char_indices().nth(max)
        {
            self.text.truncate(idx);
            self.cursor = self.cursor.min(self.text.len());
        }
    }

    fn prev_char_boundary(&self, from: usize) -> usize {
        self.text[..from]
            .char_indices()
            .next_back()
            .map_or(0, |(idx, _)| idx)
    }

    fn next_char_boundary(&self, from: usize) -> usize {
        self.text[from..]
            .chars()
            .next()
            .map_or(self.text.len(), |ch| from + ch.len_utf8())
    }

    fn prev_word_boundary(&self, from: usize) -> usize {
        let mut iter = self.text[..from].char_indices().rev().peekable();
        while let Some(&(_, ch)) = iter.peek() {
            if !ch.is_whitespace() {
                break;
            }
            iter.next();
        }
        let mut target = 0;
        for (idx, ch) in iter {
            if ch.is_whitespace() {
                target = idx + ch.len_utf8();
                break;
            }
        }
        target
    }

    fn next_word_boundary(&self, from: usize) -> usize {
        let mut iter = self.text[from..].char_indices().peekable();
        while let Some(&(_, ch)) = iter.peek() {
            if !ch.is_whitespace() {
                break;
            }
            iter.next();
        }
        for (rel, ch) in iter {
            if ch.is_whitespace() {
                return from + rel;
            }
        }
        self.text.len()
    }
}

fn sanitize_single_line(s: &str) -> String {
    s.chars().filter(|&c| c != '\r' && c != '\n').collect()
}

/// Action returned by [`TextInputHost::sync`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextInputAction {
    /// SDL text input already matches the desired state.
    None,
    /// Call `text_input.start(window)`.
    Start,
    /// Call `text_input.stop(window)`.
    Stop,
    /// The OS closed the soft keyboard while we expected it open; deactivate the active field.
    SystemStopped,
}

/// Tracks whether the application last started SDL text input, so it can distinguish the OS
/// dismissing the on-screen keyboard from the application deactivating the field.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct TextInputHost {
    started: bool,
}

impl TextInputHost {
    /// Creates a new host tracker (assuming SDL text input is initially stopped).
    #[must_use]
    pub fn new() -> Self {
        Self { started: false }
    }

    /// Computes what action to take given whether the app currently `wants_text` and whether SDL
    /// reports `sdl_active`.
    pub fn sync(&mut self, wants_text: bool, sdl_active: bool) -> TextInputAction {
        if self.started && !sdl_active {
            self.started = false;
            return TextInputAction::SystemStopped;
        }
        if wants_text && !sdl_active {
            self.started = true;
            return TextInputAction::Start;
        }
        if !wants_text && sdl_active {
            self.started = false;
            return TextInputAction::Stop;
        }
        TextInputAction::None
    }

    /// Synchronizes SDL's text input on `window` with `input`. When the OS dismisses the keyboard,
    /// calls [`TextInput::on_system_stopped`] on `input`.
    pub fn sync_sdl(&mut self, text_input: &TextInputUtil, window: &Window, input: &mut TextInput) {
        let sdl_active = text_input.is_active(window);
        match self.sync(input.wants_text_input(), sdl_active) {
            TextInputAction::None => {}
            TextInputAction::Start => text_input.start(window),
            TextInputAction::Stop => text_input.stop(window),
            TextInputAction::SystemStopped => {
                input.on_system_stopped();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_backspace_delete_and_unicode_cursor_movement() {
        let mut input = TextInput::new();
        assert!(input.insert("café"));
        assert_eq!(input.text(), "café");
        assert_eq!(input.cursor(), "café".len());

        assert!(input.move_left());
        assert_eq!(input.cursor(), "caf".len());
        assert!(input.insert("X"));
        assert_eq!(input.text(), "cafXé");

        assert!(input.backspace());
        assert_eq!(input.text(), "café");
        assert!(input.delete());
        assert_eq!(input.text(), "caf");
        assert!(!input.delete());

        assert!(input.move_home());
        assert_eq!(input.cursor(), 0);
        assert!(!input.move_left());
        assert!(input.move_end());
        assert_eq!(input.cursor(), 3);
        assert!(!input.move_right());
    }

    #[test]
    fn word_navigation_and_word_backspace() {
        let mut input = TextInput::with_text("hello world  again");
        assert!(input.move_word_left());
        assert_eq!(&input.text()[input.cursor()..], "again");
        assert!(input.move_word_left());
        assert_eq!(&input.text()[input.cursor()..], "world  again");
        assert!(input.move_word_right());
        assert_eq!(&input.text()[input.cursor()..], "  again");
        assert!(input.move_end());
        assert!(input.delete_word_backward());
        assert_eq!(input.text(), "hello world  ");
        assert!(input.delete_word_backward());
        assert_eq!(input.text(), "hello ");
    }

    #[test]
    fn strips_newlines_and_respects_max_chars() {
        let mut input = TextInput::new().with_max_chars(5);
        assert!(input.insert("ab\ncd\r\nef"));
        assert_eq!(input.text(), "abcde");
        assert!(!input.insert("z"));
    }

    #[test]
    fn caret_blink_timer_flips_and_reports_next_deadline() {
        let mut input = TextInput::new();
        assert!(!input.caret_visible());
        assert_eq!(input.next_blink_in(), None);

        assert!(input.activate());
        assert!(input.caret_visible());
        assert_eq!(input.next_blink_in(), Some(CARET_BLINK_PERIOD));

        assert!(!input.advance_blink(Duration::from_millis(200)));
        assert!(input.caret_visible());
        assert_eq!(
            input.next_blink_in(),
            Some(CARET_BLINK_PERIOD - Duration::from_millis(200))
        );

        assert!(input.advance_blink(Duration::from_millis(330)));
        assert!(!input.caret_visible());

        assert!(input.advance_blink(CARET_BLINK_PERIOD));
        assert!(input.caret_visible());

        // Editing resets blink so the caret is immediately visible again.
        assert!(input.advance_blink(CARET_BLINK_PERIOD));
        assert!(!input.caret_visible());
        assert!(input.insert("a"));
        assert!(input.caret_visible());
    }

    #[test]
    fn handle_key_routes_editing_and_submit_cancel() {
        let mut input = TextInput::with_text("hi there");
        assert_eq!(
            input.handle_key(Keycode::Backspace, Mod::LCTRLMOD),
            TextInputEvent::Changed
        );
        assert_eq!(input.text(), "hi ");
        assert_eq!(
            input.handle_key(Keycode::Home, Mod::NOMOD),
            TextInputEvent::Moved
        );
        assert_eq!(input.cursor(), 0);
        assert_eq!(
            input.handle_key(Keycode::Return, Mod::NOMOD),
            TextInputEvent::Submitted
        );
        assert_eq!(
            input.handle_key(Keycode::Escape, Mod::NOMOD),
            TextInputEvent::Cancelled
        );
        assert_eq!(
            input.handle_key(Keycode::F1, Mod::NOMOD),
            TextInputEvent::Ignored
        );
    }

    #[test]
    fn set_cursor_at_x_picks_nearest_character_boundary() {
        let font = Text::debug();
        let mut input = TextInput::with_text("abcd");
        // Debug font at main size is 16 px per char.
        let char_w = font.width("a");
        assert!(input.set_cursor_at_x(&font, char_w * 2.2));
        assert_eq!(input.cursor(), 2);
        assert!(input.set_cursor_at_x(&font, 0.0));
        assert_eq!(input.cursor(), 0);
        assert!(input.set_cursor_at_x(&font, char_w * 10.0));
        assert_eq!(input.cursor(), 4);
    }

    #[test]
    fn host_distinguishes_app_stop_from_os_dismissal() {
        let mut host = TextInputHost::new();
        // App activates text input while SDL is inactive -> Start.
        assert_eq!(host.sync(true, false), TextInputAction::Start);
        // Steady state while active -> None.
        assert_eq!(host.sync(true, true), TextInputAction::None);
        // OS dismisses soft keyboard (sdl_active drops to false while app still wants text).
        assert_eq!(host.sync(true, false), TextInputAction::SystemStopped);
        // Next frame after app calls on_system_stopped() -> None.
        assert_eq!(host.sync(false, false), TextInputAction::None);
        // App activates, then deactivates itself -> Stop.
        assert_eq!(host.sync(true, false), TextInputAction::Start);
        assert_eq!(host.sync(false, true), TextInputAction::Stop);
    }
}
