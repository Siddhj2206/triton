//! Quick Settings: toggles and levels, with sub-pages for Wi-Fi,
//! Bluetooth and sound.
//!
//! Only controls that do something are shown: a tile or
//! row exists only when the matching hardware or service does.

mod layout;
mod pages;

pub use layout::{TileId, Tiles};

pub(crate) use pages::{Host, bluetooth_content, signal_icon, sound_content, wifi_content};

use crate::metric::quick_settings as m;
use triton_design::icon::{Icon, IconStyle};
use triton_design::shape::SIZE;
use triton_design::typography::TypeStyle;
use triton_engine::ui::ClickHandler;
use triton_engine::{Edges, Element, NodeKey, ViewContext, box_, col, icon, row, text};
use triton_kit::Theme;
use triton_kit::{
    ButtonSize, ButtonTone, IconButton, SliderOptions, SliderSurface, TextInputAction,
    TextInputState, ToggleTile, icon_button, slider, toggle_tile,
};
use triton_services::{Command, LinkState, PowerProfile, Secret, SystemState, WifiSecurity};

use super::{Card, Effect, Placement};
use crate::keys::KeyPress;
use crate::monitor::Device;
use crate::shell::ShellMessage;
use crate::state::{BarStats, ShellState};
use triton_design::color::Variant;

mod state;
mod view;
pub use state::*;
use view::message;
pub(crate) use view::{awake_status, card, profile_icon};
