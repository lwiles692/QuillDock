#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum StyleId {
    #[default]
    Text = 0,
    Keyword = 1,
    String = 2,
    Comment = 3,
    Number = 4,
    Call = 5,
    Type = 6,
    Key = 7,
    Mark = 8,
    Heading = 9,
    InlineCode = 10,
    Error = 11,
}

impl StyleId {
    pub const COUNT: usize = 12;

    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Keyword,
            2 => Self::String,
            3 => Self::Comment,
            4 => Self::Number,
            5 => Self::Call,
            6 => Self::Type,
            7 => Self::Key,
            8 => Self::Mark,
            9 => Self::Heading,
            10 => Self::InlineCode,
            11 => Self::Error,
            _ => Self::Text,
        }
    }
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FontClass {
    #[default]
    Prose = 0,
    Mono = 1,
}

pub const RUN_FLAG_BOLD: u8 = 1 << 0;
pub const RUN_FLAG_INLINE_CODE_BG: u8 = 1 << 1;
pub const RUN_FLAG_ERROR_SQUIGGLE: u8 = 1 << 2;

/// Semantic RGB colors (0xRRGGBB) shared across macOS and Windows.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemePalette {
    pub background: u32,
    pub foreground: u32,
    pub secondary: u32,
    pub border: u32,
    pub accent: u32,
    pub selection_bg: u32,
    pub search_match_bg: u32,
    pub search_active_bg: u32,
    pub inline_code_bg: u32,
    pub error_underline: u32,
    pub placeholder: u32,
    pub styles: [u32; StyleId::COUNT],
}

impl ThemePalette {
    pub fn light() -> Self {
        Self {
            background: 0xFFFFFF,
            foreground: 0x222226,
            secondary: 0x5A5D6E,
            border: 0xE1E2E9,
            accent: 0x4A54D6,
            selection_bg: 0xCBD5FF,
            search_match_bg: 0xFFE9A8,
            search_active_bg: 0xFFB84D,
            inline_code_bg: 0xF1F2F7,
            error_underline: 0xD93025,
            placeholder: 0x8E92A4,
            styles: [
                0x222226, // Text
                0x9232A7, // Keyword
                0x087047, // String
                0x647285, // Comment
                0xAF4A0D, // Number
                0x1D55B2, // Call
                0x036B83, // Type
                0x994054, // Key
                0x674BB9, // Mark
                0x1A2038, // Heading
                0x8C3258, // InlineCode
                0xD93025, // Error
            ],
        }
    }

    pub fn dark() -> Self {
        Self {
            background: 0x1D1E22,
            foreground: 0xF1F1F6,
            secondary: 0xB4B7C7,
            border: 0x363840,
            accent: 0x6F7AFF,
            selection_bg: 0x35427A,
            search_match_bg: 0x5C4B1C,
            search_active_bg: 0x8A5B14,
            inline_code_bg: 0x2A2C34,
            error_underline: 0xFF6B63,
            placeholder: 0x737789,
            styles: [
                0xF1F1F6, // Text
                0xE6A0FF, // Keyword
                0x8FD8AE, // String
                0x9DAEC2, // Comment
                0xFFB97D, // Number
                0x94BCFF, // Call
                0x68D4E4, // Type
                0xFF9EA9, // Key
                0xC3AFFF, // Mark
                0xFFFFFF, // Heading
                0xF7A8C4, // InlineCode
                0xFF6B63, // Error
            ],
        }
    }

    pub fn for_mode(dark: bool) -> Self {
        if dark {
            Self::dark()
        } else {
            Self::light()
        }
    }
}
