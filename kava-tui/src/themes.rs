//! Built-in color themes (`style.theme`, `kava.theme(name)`, the `c` key).

pub struct Theme {
   pub name: &'static str,
   /// Gradient stops, bottom/first to top/last.
   pub colors: &'static [&'static str],
   /// Suggested background (used only when the config sets no colors of its own).
   pub background: Option<&'static str>,
}

pub const THEMES: &[Theme] = &[
   Theme { name: "ember", colors: &["#3b0d0c", "#8a1c13", "#d9481c", "#f99d2a", "#ffe08a"], background: None },
   Theme { name: "aurora", colors: &["#0b3d5c", "#1b9e8f", "#7ce38b", "#c9f27a", "#f3a6ff"], background: None },
   Theme { name: "synthwave", colors: &["#2d1b69", "#6a2c91", "#c13584", "#ff6b9d", "#ffd56b"], background: Some("#120a24") },
   Theme { name: "ocean", colors: &["#03045e", "#0077b6", "#00b4d8", "#90e0ef", "#caf0f8"], background: None },
   Theme { name: "forest", colors: &["#1b4332", "#2d6a4f", "#52b788", "#95d5b2", "#d8f3dc"], background: None },
   Theme { name: "sunset", colors: &["#355070", "#6d597a", "#b56576", "#e56b6f", "#eaac8b"], background: None },
   Theme { name: "candy", colors: &["#ff99c8", "#fcf6bd", "#d0f4de", "#a9def9", "#e4c1f9"], background: None },
   Theme { name: "matrix", colors: &["#003b00", "#008f11", "#00ff41", "#b6ffb6"], background: Some("#000000") },
   Theme { name: "fire", colors: &["#200000", "#8b0000", "#ff4500", "#ffa500", "#ffff66"], background: None },
   Theme { name: "ice", colors: &["#1e3a5f", "#3d6c99", "#7fb3d5", "#c6e2f5", "#ffffff"], background: None },
   Theme { name: "rainbow", colors: &["#ff0000", "#ff8800", "#ffee00", "#00dd44", "#0099ff", "#8833ff"], background: None },
   Theme { name: "nord", colors: &["#5e81ac", "#81a1c1", "#88c0d0", "#8fbcbb", "#a3be8c", "#ebcb8b"], background: Some("#2e3440") },
   Theme { name: "gruvbox", colors: &["#458588", "#689d6a", "#98971a", "#d79921", "#d65d0e", "#cc241d"], background: Some("#282828") },
   Theme { name: "dracula", colors: &["#6272a4", "#bd93f9", "#ff79c6", "#ffb86c", "#f1fa8c"], background: Some("#282a36") },
   Theme { name: "catppuccin", colors: &["#89b4fa", "#94e2d5", "#a6e3a1", "#f9e2af", "#fab387", "#f38ba8"], background: Some("#1e1e2e") },
   Theme { name: "mono", colors: &["#3a3a3a", "#9a9a9a", "#ffffff"], background: None },
   Theme { name: "cava", colors: &["#1793d1"], background: None },
];

pub fn get(name: &str) -> Option<&'static Theme> {
   let name = name.trim();
   THEMES.iter().find(|t| t.name.eq_ignore_ascii_case(name))
}

pub fn names() -> Vec<&'static str> {
   THEMES.iter().map(|t| t.name).collect()
}

/// The theme after (or before) `name`, wrapping.
pub fn step(name: &str, forward: bool) -> &'static Theme {
   let i = THEMES.iter().position(|t| t.name.eq_ignore_ascii_case(name.trim())).unwrap_or(0);
   let n = THEMES.len();
   &THEMES[if forward { (i + 1) % n } else { (i + n - 1) % n }]
}

#[cfg(test)]
mod tests {
   #[test]
   fn all_colors_parse() {
      for t in super::THEMES {
         for c in t.colors.iter().chain(t.background.iter()) {
            assert!(crate::settings::parse_color(c).is_some(), "{} {c}", t.name);
         }
      }
   }
}
