pub const MOD_CTRL: u32 = 1 << 0;
pub const MOD_SHIFT: u32 = 1 << 1;
pub const MOD_ALT: u32 = 1 << 2;
pub const MOD_META: u32 = 1 << 3;

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HotkeySpec {
    pub modifiers: u32,
    /// ASCII uppercase letter ('A'..'Z'), digit ('0'..'9'), 0x20 (Space),
    /// or function key code 0x70..=0x7B (F1..=F12).
    pub key_code: u32,
}

impl HotkeySpec {
    pub const fn new(modifiers: u32, key_code: u32) -> Self {
        Self {
            modifiers,
            key_code,
        }
    }

    pub fn is_valid(&self) -> bool {
        let has_primary_mod = (self.modifiers & (MOD_CTRL | MOD_ALT | MOD_META)) != 0;
        let is_fn = (0x70..=0x7B).contains(&self.key_code);
        let is_allowed_key = self.key_code == 0x20
            || (b'A' as u32..=b'Z' as u32).contains(&self.key_code)
            || (b'0' as u32..=b'9' as u32).contains(&self.key_code)
            || is_fn;
        is_allowed_key && (has_primary_mod || is_fn)
    }

    pub fn defaults() -> [Self; 4] {
        [
            Self::new(MOD_CTRL | MOD_SHIFT, 0x20),
            Self::new(MOD_CTRL | MOD_SHIFT, b'J' as u32),
            Self::new(MOD_CTRL | MOD_ALT, b'J' as u32),
            Self::new(MOD_ALT | MOD_SHIFT, 0x20),
        ]
    }

    pub fn format(&self, mac_symbols: bool) -> String {
        let mut out = String::new();
        if mac_symbols {
            if self.modifiers & MOD_CTRL != 0 {
                out.push('⌃');
            }
            if self.modifiers & MOD_ALT != 0 {
                out.push('⌥');
            }
            if self.modifiers & MOD_SHIFT != 0 {
                out.push('⇧');
            }
            if self.modifiers & MOD_META != 0 {
                out.push('⌘');
            }
        } else {
            let mut parts = Vec::new();
            if self.modifiers & MOD_CTRL != 0 {
                parts.push("Ctrl");
            }
            if self.modifiers & MOD_ALT != 0 {
                parts.push("Alt");
            }
            if self.modifiers & MOD_SHIFT != 0 {
                parts.push("Shift");
            }
            if self.modifiers & MOD_META != 0 {
                parts.push("Win");
            }
            out.push_str(&parts.join(" + "));
            if !parts.is_empty() {
                out.push_str(" + ");
            }
        }
        if self.key_code == 0x20 {
            out.push_str("Space");
        } else if (b'A' as u32..=b'Z' as u32).contains(&self.key_code)
            || (b'0' as u32..=b'9' as u32).contains(&self.key_code)
        {
            out.push(char::from_u32(self.key_code).unwrap_or('?'));
        } else if (0x70..=0x7B).contains(&self.key_code) {
            out.push_str(&format!("F{}", self.key_code - 0x6F));
        } else {
            out.push('?');
        }
        out
    }

    pub fn to_storage_string(&self) -> String {
        format!("{}:{}", self.modifiers, self.key_code)
    }

    pub fn from_storage_string(s: &str) -> Option<Self> {
        let (m, k) = s.split_once(':')?;
        let spec = Self {
            modifiers: m.parse().ok()?,
            key_code: k.parse().ok()?,
        };
        if spec.is_valid() {
            Some(spec)
        } else {
            None
        }
    }
}
