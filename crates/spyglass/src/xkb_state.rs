use std::fmt;

use xkbcommon::xkb::{self};

use crate::config::{Binding, spyglass::config::types::Modifiers};

pub struct XkbState {
    ctx: xkb::Context,
    keymap: Option<xkb::Keymap>,
    state: Option<xkb::State>,
}

impl XkbState {
    pub fn new() -> Self {
        Self {
            ctx: xkb::Context::new(xkb::CONTEXT_NO_FLAGS),
            keymap: None,
            state: None,
        }
    }

    pub fn set_keymap(&mut self, fd: std::os::fd::OwnedFd, size: u32) -> String {
        let keymap = unsafe {
            xkb::Keymap::new_from_fd(
                &self.ctx,
                fd,
                size as usize,
                xkb::KEYMAP_FORMAT_TEXT_V1,
                xkb::KEYMAP_COMPILE_NO_FLAGS,
            )
        }
        .ok()
        .flatten()
        .expect("bad keymap");
        self.state = Some(xkb::State::new(&keymap));

        let string = keymap.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1);

        self.keymap = Some(keymap);

        string
    }

    pub fn update_mods(&mut self, depressed: u32, latched: u32, locked: u32, group: u32) {
        let Some(state) = &mut self.state else { return };

        state.update_mask(depressed, latched, locked, 0, 0, group);
    }

    pub fn event_binding(&self, evdev_key: u32) -> Option<Binding> {
        let Some(ref state) = self.state else {
            return None;
        };
        let Some(ref keymap) = self.keymap else {
            return None;
        };

        let mut modifiers = Modifiers::default();
        for (m, modifier) in [
            (xkb::MOD_NAME_CTRL, Modifiers::CTRL),
            (xkb::MOD_NAME_ALT, Modifiers::ALT),
            (xkb::MOD_NAME_SHIFT, Modifiers::SHIFT),
            (xkb::MOD_NAME_LOGO, Modifiers::LOGO),
        ] {
            if state.mod_name_is_active(m, xkb::STATE_MODS_EFFECTIVE) {
                modifiers = modifiers | modifier;
            }
        }

        let code = xkb::Keycode::new(evdev_key + 8);
        let layout = state.key_get_layout(code);
        let keysym = *keymap.key_get_syms_by_level(code, layout, 0).first()?;

        Some(Binding {
            keysym: keysym.raw(),
            modifiers,
        })
    }

    /// get standard config string for a key
    /// used by `parse-binding` from wasm
    fn config_key_string(&self, evdev_key: u32) -> Option<String> {
        let state = self.state.as_ref()?;
        let keymap = self.keymap.as_ref()?;
        let code = xkb::Keycode::new(evdev_key + 8);

        let layout = state.key_get_layout(code);
        let sym = *keymap.key_get_syms_by_level(code, layout, 0).first()?;

        let mut name = xkb::keysym_get_name(sym);
        if name.chars().count() == 1 {
            name = name.to_uppercase();
        }

        let mut parts = Vec::new();
        for (m, label) in [
            (xkb::MOD_NAME_CTRL, "Ctrl"),
            (xkb::MOD_NAME_ALT, "Alt"),
            (xkb::MOD_NAME_SHIFT, "Shift"),
            (xkb::MOD_NAME_LOGO, "Super"),
        ] {
            if state.mod_name_is_active(m, xkb::STATE_MODS_EFFECTIVE) {
                parts.push(label.to_string());
            }
        }

        parts.push(name);

        Some(parts.join("-"))
    }

    #[cfg(test)]
    fn set_keymap_obj(&mut self, keymap: xkb::Keymap) {
        self.state = Some(xkb::State::new(&keymap));
        self.keymap = Some(keymap);
    }
}

impl Binding {
    pub fn deserialize_binding(s: &str) -> Result<Self, String> {
        let mut parts: Vec<&str> = s.split('-').collect();
        let key = parts.pop().filter(|k| !k.is_empty()).ok_or("empty key")?;

        let mut modifiers = Modifiers::empty();
        for p in parts {
            modifiers |= match p.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => Modifiers::CTRL,
                "alt" => Modifiers::ALT,
                "shift" => Modifiers::SHIFT,
                "super" | "logo" | "mod4" => Modifiers::LOGO,
                other => return Err(format!("unknown modifier {other:?}")),
            };
        }

        let sym = xkb::keysym_from_name(key, xkb::KEYSYM_CASE_INSENSITIVE);
        if sym.raw() == 0 {
            return Err(format!("unknown key {key:?}"));
        }

        Ok(Self {
            keysym: xkb::keysym_to_utf32(sym),
            modifiers,
        })
    }
}

impl fmt::Display for Binding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut name = xkb::keysym_get_name(self.keysym.into());

        if name.chars().count() == 1 {
            name = name.to_uppercase();
        }

        for (flag, label) in [
            (Modifiers::CTRL, "Ctrl"),
            (Modifiers::ALT, "Alt"),
            (Modifiers::SHIFT, "Shift"),
            (Modifiers::LOGO, "Super"),
        ] {
            if self.modifiers.contains(flag) {
                write!(f, "{label}-")?;
            }
        }

        f.write_str(&name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn xkb_with(layout: &str, variant: &str) -> XkbState {
        let mut x = XkbState::new();
        let keymap = xkb::Keymap::new_from_names(
            &x.ctx,
            "evdev",
            "pc105",
            layout,
            variant,
            None,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )
        .expect("test keymap compile failed");

        x.set_keymap_obj(keymap);

        x
    }

    fn mask_modifiers(x: &XkbState, names: &[&str]) -> u32 {
        let km = x.keymap.as_ref().unwrap();
        names.iter().fold(0, |m, n| m | (1 << km.mod_get_index(n)))
    }

    #[test]
    fn letter_t() {
        let x = xkb_with("us", "");
        assert_eq!(
            x.config_key_string(input_event_codes::KEY_T!()).as_deref(),
            Some("T")
        );
    }

    #[test]
    fn shift_t() {
        let mut x = xkb_with("us", "");
        let m = mask_modifiers(&x, &[xkb::MOD_NAME_SHIFT]);

        x.update_mods(m, 0, 0, 0);

        assert_eq!(
            x.config_key_string(input_event_codes::KEY_T!()).as_deref(),
            Some("Shift-T")
        );
    }

    #[test]
    fn ctrl_shift_t() {
        let mut x = xkb_with("us", "");
        let m = mask_modifiers(&x, &[xkb::MOD_NAME_SHIFT, xkb::MOD_NAME_CTRL]);

        x.update_mods(m, 0, 0, 0);

        assert_eq!(
            x.config_key_string(input_event_codes::KEY_T!()).as_deref(),
            Some("Ctrl-Shift-T")
        );
    }

    #[test]
    fn stable_modifier_order() {
        let mut x = xkb_with("us", "");
        let m = mask_modifiers(
            &x,
            // "wrong" order modifiers
            &[xkb::MOD_NAME_SHIFT, xkb::MOD_NAME_CTRL, xkb::MOD_NAME_ALT],
        );
        x.update_mods(m, 0, 0, 0);
        assert_eq!(
            x.config_key_string(input_event_codes::KEY_T!()).as_deref(),
            // stable order compared to passed modifier order
            Some("Ctrl-Alt-Shift-T")
        );
    }

    #[test]
    fn shift_digit() {
        let mut x = xkb_with("us", "");
        let m = mask_modifiers(&x, &[xkb::MOD_NAME_SHIFT]);
        x.update_mods(m, 0, 0, 0);

        assert_eq!(
            x.config_key_string(input_event_codes::KEY_1!()).as_deref(),
            Some("Shift-1")
        );
    }

    #[test]
    fn devorak() {
        let x = xkb_with("us", "dvorak");
        assert_eq!(
            x.config_key_string(input_event_codes::KEY_T!()).as_deref(),
            Some("Y")
        );
    }

    #[test]
    fn clear_modifiers() {
        let mut x = xkb_with("us", "");
        let m = mask_modifiers(&x, &[xkb::MOD_NAME_SHIFT]);
        x.update_mods(m, 0, 0, 0);
        x.update_mods(0, 0, 0, 0);

        assert_eq!(
            x.config_key_string(input_event_codes::KEY_1!()).as_deref(),
            Some("1")
        );
    }
}
