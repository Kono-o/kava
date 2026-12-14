//! Key names and the built-in actions they trigger.

use katatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// Name of a key press as used in `keys = { ... }` and `on_key`: `"q"`, `"Q"`, `"space"`,
/// `"ctrl+r"`, `"alt+up"`, `"f5"`, `"shift+tab"`.
pub fn name(key: &KeyEvent) -> Option<String> {
   let base = match key.code {
      KeyCode::Char(' ') => "space".to_string(),
      KeyCode::Char(c) => c.to_string(),
      KeyCode::Enter => "enter".into(),
      KeyCode::Esc => "esc".into(),
      KeyCode::Tab => "tab".into(),
      KeyCode::BackTab => "shift+tab".into(),
      KeyCode::Backspace => "backspace".into(),
      KeyCode::Delete => "delete".into(),
      KeyCode::Insert => "insert".into(),
      KeyCode::Up => "up".into(),
      KeyCode::Down => "down".into(),
      KeyCode::Left => "left".into(),
      KeyCode::Right => "right".into(),
      KeyCode::Home => "home".into(),
      KeyCode::End => "end".into(),
      KeyCode::PageUp => "pageup".into(),
      KeyCode::PageDown => "pagedown".into(),
      KeyCode::F(n) => format!("f{n}"),
      _ => return None,
   };
   let mut prefix = String::new();
   let m = key.modifiers;
   if m.contains(KeyModifiers::CONTROL) {
      prefix.push_str("ctrl+");
   }
   if m.contains(KeyModifiers::ALT) {
      prefix.push_str("alt+");
   }
   // Shift is already in the character ("Q"); name it only for other keys.
   let is_char = matches!(key.code, KeyCode::Char(c) if c != ' ');
   if m.contains(KeyModifiers::SHIFT) && !is_char && key.code != KeyCode::BackTab {
      prefix.push_str("shift+");
   }
   Some(prefix + &base)
}

/// Built-in key bindings: `(key, action, description)`.
pub const DEFAULTS: &[(&str, &str, &str)] = &[
   ("q", "quit", "quit"),
   ("esc", "quit", ""),
   ("r", "reload", "reload config"),
   ("h", "help", "show keys"),
   ("?", "help", ""),
   ("f12", "toggle_debug", "debug bar"),
   ("s", "next_shape", "next shape"),
   ("S", "prev_shape", "previous shape"),
   ("c", "next_theme", "next theme"),
   ("C", "prev_theme", "previous theme"),
   ("d", "next_direction", "next direction"),
   ("D", "prev_direction", "previous direction"),
   ("m", "cycle_stereo", "stereo layout"),
   ("M", "cycle_channels", "channel mode"),
   ("up", "sensitivity_up", "sensitivity +"),
   ("down", "sensitivity_down", "sensitivity -"),
   ("a", "toggle_autosens", "autosens"),
   ("p", "toggle_peaks", "peaks"),
   ("o", "toggle_overlay", "overlay"),
   ("f", "toggle_fps", "fps counter"),
   ("w", "toggle_waves", "waves filter"),
   ("g", "cycle_monstercat", "monstercat filter"),
   ("+", "wider", "wider bars"),
   ("=", "wider", ""),
   ("-", "narrower", "narrower bars"),
   ("]", "more_spacing", "more spacing"),
   ("[", "less_spacing", "less spacing"),
   ("space", "play_pause", "play/pause"),
   ("n", "next_track", "next track"),
   ("b", "previous_track", "previous track"),
   ("right", "seek_forward", "seek +5s"),
   ("left", "seek_backward", "seek -5s"),
];

pub fn default_action(key: &str) -> Option<&'static str> {
   DEFAULTS.iter().find(|(k, ..)| *k == key).map(|(_, a, _)| *a)
}

/// Every action name.
pub fn actions() -> Vec<&'static str> {
   let mut v: Vec<&str> = DEFAULTS.iter().map(|(_, a, _)| *a).collect();
   v.dedup();
   v.sort_unstable();
   v.dedup();
   v
}

pub fn help() -> String {
   DEFAULTS
      .iter()
      .filter(|(.., d)| !d.is_empty())
      .map(|(k, _, d)| format!("{k:>6}  {d}"))
      .collect::<Vec<_>>()
      .join("\n")
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn names() {
      let k = |code, m| name(&KeyEvent::new(code, m)).unwrap();
      assert_eq!(k(KeyCode::Char('Q'), KeyModifiers::SHIFT), "Q");
      assert_eq!(k(KeyCode::Char('r'), KeyModifiers::CONTROL), "ctrl+r");
      assert_eq!(k(KeyCode::Char(' '), KeyModifiers::NONE), "space");
      assert_eq!(k(KeyCode::Up, KeyModifiers::SHIFT | KeyModifiers::ALT), "alt+shift+up");
      assert_eq!(k(KeyCode::F(5), KeyModifiers::NONE), "f5");
      assert_eq!(default_action("s"), Some("next_shape"));
      assert!(actions().contains(&"quit"));
   }
}
