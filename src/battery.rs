//! Result types shared by every battery-reading method.

use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Empty,
    Critical,
    Low,
    Medium,
    Full,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Charge {
    /// The device reported a real percentage.
    Percent(u8),
    /// The device only reports coarse steps. Never converted to a percentage.
    Level(Level),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reading {
    pub charge: Charge,
    /// `None` when the method does not report charging.
    pub charging: Option<bool>,
    /// The device is disconnected, so this is an old value stored by Windows.
    pub last_known: bool,
}

/// The readings (some devices have several batteries), or why there are none.
pub type Outcome = Result<Vec<Reading>, String>;

impl fmt::Display for Reading {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.charge {
            Charge::Percent(p) => write!(f, "{p}%")?,
            Charge::Level(l) => write!(f, "{l:?} (coarse level)")?,
        }
        if self.charging == Some(true) {
            write!(f, ", charging")?;
        }
        if self.last_known {
            write!(f, ", last known (disconnected or asleep)")?;
        }
        Ok(())
    }
}

/// What a device is, for its icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Gamepad,
    Headphones,
    Keyboard,
    Mouse,
    Phone,
    Other,
}
