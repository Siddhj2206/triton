//! Naming keys and modifiers the way the UI sees them.

use smithay_client_toolkit::seat::keyboard::KeyEvent;

use super::*;

pub(super) fn to_modifiers(m: XkbModifiers) -> Modifiers {
    Modifiers {
        ctrl: m.ctrl,
        shift: m.shift,
        alt: m.alt,
        logo: m.logo,
        caps_lock: m.caps_lock,
    }
}

pub(super) fn map_keysym(keysym: Keysym, utf8: Option<&str>) -> Key {
    match keysym {
        Keysym::Page_Up | Keysym::KP_Page_Up => Key::PageUp,
        Keysym::Page_Down | Keysym::KP_Page_Down => Key::PageDown,
        Keysym::Shift_L | Keysym::Shift_R => Key::Shift,
        Keysym::Control_L | Keysym::Control_R => Key::Ctrl,
        Keysym::Alt_L | Keysym::Alt_R | Keysym::Meta_L | Keysym::Meta_R => Key::Alt,
        Keysym::Super_L | Keysym::Super_R => Key::Super,
        Keysym::Escape => Key::Escape,
        Keysym::Return | Keysym::KP_Enter => Key::Enter,
        Keysym::Tab | Keysym::ISO_Left_Tab => Key::Tab,
        Keysym::BackSpace => Key::BackSpace,
        Keysym::Delete | Keysym::KP_Delete => Key::Delete,
        Keysym::Left | Keysym::KP_Left => Key::Left,
        Keysym::Right | Keysym::KP_Right => Key::Right,
        Keysym::Up | Keysym::KP_Up => Key::Up,
        Keysym::Down | Keysym::KP_Down => Key::Down,
        Keysym::Home | Keysym::KP_Home => Key::Home,
        Keysym::End | Keysym::KP_End => Key::End,
        Keysym::space => Key::Space,
        // With Ctrl held the text is a control code, so the key is named by
        // what it is labelled instead.
        _ => utf8
            .and_then(|s| s.chars().next())
            .filter(|c| !c.is_control())
            .or_else(|| keysym.key_char().filter(|c| !c.is_control()))
            .map_or(Key::Other, Key::Char),
    }
}

impl<A: ShellApp> Runtime<A> {
    /// The name of what the key says unshifted, preferring a Latin layout as
    /// niri does when it matches a shortcut.
    pub(super) fn base_key_name(&self, event: &KeyEvent) -> String {
        let code = xkb::Keycode::new(event.raw_code + 8);
        let base = self.keymap.as_ref().and_then(|keymap| {
            let level_0 = |layout| {
                keymap
                    .key_get_syms_by_level(code, layout, 0)
                    .first()
                    .copied()
            };
            let current = level_0(self.layout);
            let latin = |sym: &Keysym| sym.raw() < 0x80 || sym.raw() >= 0xfd00;
            current.filter(latin).or_else(|| {
                (0..keymap.num_layouts_for_key(code))
                    .filter_map(level_0)
                    .find(latin)
                    .or(current)
            })
        });
        xkb::keysym_get_name(base.unwrap_or(event.keysym))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_letter_keeps_its_name_while_ctrl_is_held() {
        // Ctrl+V reaches the client as the keysym `v` with the text U+0016.
        assert_eq!(map_keysym(Keysym::v, Some("\u{16}")), Key::Char('v'));
        assert_eq!(map_keysym(Keysym::V, Some("\u{16}")), Key::Char('V'));
        assert_eq!(map_keysym(Keysym::F5, None), Key::Other);
    }
}
