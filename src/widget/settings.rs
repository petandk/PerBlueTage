//! Settings, stored as `key=value` lines in %APPDATA%\PerBlueTage\settings.txt.

use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Style {
    #[default]
    Classic,
    Modern,
}

/// Lowest card opacity, in percent. Below this the card is hard to find.
pub const MIN_OPACITY: u8 = 20;

/// Choices for the refresh interval, in minutes.
pub const INTERVALS: [u32; 4] = [1, 5, 15, 30];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Right and top edges of the widget. `None` means the default corner.
    pub position: Option<(i32, i32)>,
    pub visible: bool,
    pub locked: bool,
    pub theme: Theme,
    pub style: Style,
    /// Opacity of the card background, in percent.
    pub opacity: u8,
    pub minutes: u32,
    /// (ID, name) of devices the user hid. The name is for the menu.
    pub hidden: Vec<(String, String)>,
}

impl Default for Settings {
    fn default() -> Self {
        Self { position: None, visible: true, locked: false, theme: Theme::System, style: Style::Classic, opacity: 90, minutes: 5, hidden: Vec::new() }
    }
}

impl Settings {
    pub fn load() -> Self {
        file().and_then(|f| std::fs::read_to_string(f).ok()).map(|t| Self::parse(&t)).unwrap_or_default()
    }

    /// Writes a temporary file first, so a crash cannot leave half a file.
    pub fn save(&self) -> std::io::Result<()> {
        let file = file().ok_or(std::io::ErrorKind::NotFound)?;
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let temp = file.with_extension("tmp");
        std::fs::write(&temp, self.format())?;
        std::fs::rename(temp, file)
    }

    pub fn is_hidden(&self, id: &str) -> bool {
        self.hidden.iter().any(|(h, _)| h == id)
    }

    /// Unknown or invalid lines are ignored and keep the default.
    fn parse(text: &str) -> Self {
        let mut s = Self::default();
        for (key, value) in text.lines().filter_map(|l| l.split_once('=')) {
            match key {
                "position" => {
                    s.position = value.split_once(',').and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)));
                }
                "visible" => s.visible = value != "false",
                "locked" => s.locked = value == "true",
                "theme" => {
                    s.theme = match value {
                        "light" => Theme::Light,
                        "dark" => Theme::Dark,
                        _ => Theme::System,
                    }
                }
                "style" => s.style = if value == "modern" { Style::Modern } else { Style::Classic },
                "opacity" => {
                    if let Some(o) = value.parse().ok().filter(|o| (MIN_OPACITY..=100).contains(o)) {
                        s.opacity = o;
                    }
                }
                "minutes" => {
                    if let Some(m) = value.parse().ok().filter(|m| INTERVALS.contains(m)) {
                        s.minutes = m;
                    }
                }
                "hidden" => {
                    if let Some((id, name)) = value.split_once('|') {
                        s.hidden.push((id.into(), name.into()));
                    }
                }
                _ => {}
            }
        }
        s
    }

    fn format(&self) -> String {
        let theme = match self.theme {
            Theme::System => "system",
            Theme::Light => "light",
            Theme::Dark => "dark",
        };
        let style = if self.style == Style::Modern { "modern" } else { "classic" };
        let mut t = format!(
            "visible={}\nlocked={}\ntheme={theme}\nstyle={style}\nopacity={}\nminutes={}\n",
            self.visible, self.locked, self.opacity, self.minutes
        );
        if let Some((x, y)) = self.position {
            t += &format!("position={x},{y}\n");
        }
        for (id, name) in &self.hidden {
            t += &format!("hidden={id}|{}\n", name.replace(['\r', '\n'], " "));
        }
        t
    }
}

fn file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("PerBlueTage").join("settings.txt"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let s = Settings {
            position: Some((-20, 35)),
            visible: false,
            locked: true,
            theme: Theme::Dark,
            style: Style::Modern,
            opacity: 45,
            minutes: 15,
            hidden: vec![("bt:aabbccddeeff".into(), "A = B | C".into())],
        };
        assert_eq!(Settings::parse(&s.format()), s);
    }

    #[test]
    fn bad_values_keep_defaults() {
        assert_eq!(Settings::parse("opacity=5\nminutes=0\ntheme=x\nposition=1\nnonsense\nhidden=x\n"), Settings::default());
    }
}
