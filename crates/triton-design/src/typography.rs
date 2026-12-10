//! The type scale. Jost for display, Google Sans Flex for UI, JetBrains Mono for
//! code. Icons are in [`crate::icon`]; the font files are in [`crate::fonts`].

use crate::tokens;

/// Font weight: only the weights the bundled faces ship. cosmic-text picks a
/// face only on an exact weight, so any other weight would fall back to
/// another family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Weight {
    #[default]
    Normal,
    Medium,
    Semibold,
    /// 650: the bar clock's time.
    Emphatic,
}

impl Weight {
    /// Numeric OpenType weight.
    pub const fn numeric(self) -> u16 {
        match self {
            Weight::Normal => 400,
            Weight::Medium => 500,
            Weight::Semibold => 600,
            Weight::Emphatic => 650,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Family {
    /// Jost: clock, headings, OSD numbers.
    Display,
    /// Google Sans Flex: everything else.
    Ui,
    /// JetBrains Mono: code and key caps.
    Mono,
}

impl Family {
    pub const fn name(self) -> &'static str {
        match self {
            Family::Display => "Jost",
            Family::Ui => "Google Sans Flex",
            Family::Mono => "JetBrains Mono",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TypeStyle {
    pub size: f32,
    pub line_height: f32,
    pub weight: Weight,
    pub family: Family,
    /// Letter spacing as a fraction of `size`.
    pub tracking: f32,
    pub uppercase: bool,
}

impl TypeStyle {
    pub const DISPLAY: TypeStyle = tokens::TYPE_DISPLAY;
    pub const HEADLINE_L: TypeStyle = tokens::TYPE_HEADLINE_L;
    pub const HEADLINE_M: TypeStyle = tokens::TYPE_HEADLINE_M;
    pub const TITLE_L: TypeStyle = tokens::TYPE_TITLE_L;
    pub const TITLE_M: TypeStyle = tokens::TYPE_TITLE_M;
    pub const BODY_L: TypeStyle = tokens::TYPE_BODY_L;
    pub const BODY_M: TypeStyle = tokens::TYPE_BODY_M;
    pub const BODY_S: TypeStyle = tokens::TYPE_BODY_S;
    pub const LABEL_L: TypeStyle = tokens::TYPE_LABEL_L;
    /// Field text and menu rows.
    pub const LABEL_M: TypeStyle = tokens::TYPE_LABEL_M;
    pub const LABEL_S: TypeStyle = tokens::TYPE_LABEL_S;
    /// Supporting lines: field errors, tooltips.
    pub const LABEL_XS: TypeStyle = tokens::TYPE_LABEL_XS;
    /// Counts in badges and words on key hints.
    pub const CAPTION: TypeStyle = tokens::TYPE_CAPTION;
    pub const MONO: TypeStyle = tokens::TYPE_MONO;
    /// Key caps.
    pub const KEYCAP: TypeStyle = tokens::TYPE_KEYCAP;
    /// The bar clock's time and date.
    pub const CLOCK: TypeStyle = tokens::TYPE_CLOCK;
    pub const CLOCK_DATE: TypeStyle = tokens::TYPE_CLOCK_DATE;
    /// Jost numerals: workspace labels, OSD value.
    pub const WORKSPACE: TypeStyle = tokens::TYPE_WORKSPACE;
    pub const NUMERAL: TypeStyle = tokens::TYPE_NUMERAL;
    /// Lock and greeter screen date and user name.
    pub const SESSION_DATE: TypeStyle = tokens::TYPE_SESSION_DATE;
    pub const SESSION_NAME: TypeStyle = tokens::TYPE_SESSION_NAME;
    /// The weather view's temperature now.
    pub const TEMPERATURE: TypeStyle = tokens::TYPE_TEMPERATURE;

    /// Every role in the scale.
    pub const ALL: &[TypeStyle] = tokens::TYPE_ALL;

    /// Line height as a multiple of the size.
    pub fn line_height_relative(self) -> f32 {
        self.line_height / self.size
    }
}
