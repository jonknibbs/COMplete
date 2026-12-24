//! The startup setting for what happens after a power-on with a cartridge
//! in slot 1.

/// What the app does after a power-on with slot 1 filled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CartStart {
    /// Nothing: the BIOS plays its intro and waits on its menu.
    #[default]
    Menu,
    /// Selects the Cartridge icon once the BIOS menu is up.
    Select,
    /// Boot into game: no intro or menu, and the rest fast-forwarded.
    Direct,
}

impl CartStart {
    pub(crate) const ALL: [CartStart; 3] = [CartStart::Menu, CartStart::Select, CartStart::Direct];

    /// The value in the settings file, under `auto_launch`.
    pub(crate) fn id(self) -> &'static str {
        match self {
            CartStart::Menu => "false",
            CartStart::Select => "true",
            CartStart::Direct => "direct",
        }
    }

    pub(crate) fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|choice| choice.id() == id)
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            CartStart::Menu => "Start on the BIOS menu",
            CartStart::Select => "Auto-launch cartridge",
            CartStart::Direct => "Boot straight into the game",
        }
    }

    pub(crate) fn hint(self) -> &'static str {
        match self {
            CartStart::Menu => {
                "The BIOS plays its intro and waits on its menu, as the console does"
            }
            CartStart::Select => {
                "After inserting a slot 1 cartridge, select it on the BIOS menu automatically"
            }
            CartStart::Direct => {
                "After inserting a slot 1 cartridge, skip the BIOS intro and menu and start the game \
                 (as Emulation > Boot into game does)"
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip_and_keep_the_earlier_true_and_false() {
        for choice in CartStart::ALL {
            assert_eq!(CartStart::from_id(choice.id()), Some(choice));
        }
        assert_eq!(CartStart::from_id("false"), Some(CartStart::Menu));
        assert_eq!(CartStart::from_id("true"), Some(CartStart::Select));
        assert_eq!(CartStart::from_id("yes"), None);
    }
}
