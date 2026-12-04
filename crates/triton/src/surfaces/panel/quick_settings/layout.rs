//! Which tiles Quick Settings shows, in what order. Kept in `config.kdl` as
//! `quick-settings { tiles "wifi bluetooth …" }`. A tile for hardware the
//! machine lacks still hides itself.

use crate::monitor::Device;

/// A tile Quick Settings can hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TileId {
    Wifi,
    Bluetooth,
    Sound,
    Vpn,
    NightLight,
    DarkMode,
    Power,
    Caffeinate,
    AutoRotate,
    Airplane,
    /// One of the machine's readings, which opens its graph.
    Reading(Device),
}

impl TileId {
    pub const ALL: [Self; 15] = [
        Self::Wifi,
        Self::Bluetooth,
        Self::Sound,
        Self::Vpn,
        Self::NightLight,
        Self::DarkMode,
        Self::Power,
        Self::Caffeinate,
        Self::AutoRotate,
        Self::Airplane,
        Self::Reading(Device::Cpu),
        Self::Reading(Device::Memory),
        Self::Reading(Device::Gpu),
        Self::Reading(Device::Network),
        Self::Reading(Device::Disk),
    ];

    /// How `config.kdl` spells it.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Wifi => "wifi",
            Self::Bluetooth => "bluetooth",
            Self::Sound => "sound",
            Self::Vpn => "vpn",
            Self::NightLight => "night-light",
            Self::DarkMode => "dark-mode",
            Self::Power => "power-mode",
            Self::Caffeinate => "caffeinate",
            Self::AutoRotate => "auto-rotate",
            Self::Airplane => "airplane-mode",
            Self::Reading(Device::Cpu) => "processor",
            Self::Reading(Device::Memory) => "memory",
            Self::Reading(Device::Gpu) => "graphics",
            Self::Reading(Device::Network) => "network-speed",
            Self::Reading(Device::Disk) => "disk",
        }
    }

    /// What Settings calls it.
    pub const fn title(self) -> &'static str {
        match self {
            Self::Wifi => "Wi-Fi",
            Self::Bluetooth => "Bluetooth",
            Self::Sound => "Sound",
            Self::Vpn => "VPN",
            Self::NightLight => "Night light",
            Self::DarkMode => "Dark mode",
            Self::Power => "Power mode",
            Self::Caffeinate => "Caffeinate",
            Self::AutoRotate => "Auto rotate",
            Self::Airplane => "Airplane mode",
            Self::Reading(Device::Network) => "Network speed",
            Self::Reading(device) => device.name(),
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tile| tile.name() == name)
    }
}

fn index(tile: TileId) -> usize {
    TileId::ALL
        .iter()
        .position(|t| *t == tile)
        .unwrap_or_default()
}

/// The tiles shown and their order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tiles {
    /// Indexed as [`TileId::ALL`]: each shown tile's place.
    places: [Option<u8>; TileId::ALL.len()],
}

impl Default for Tiles {
    /// Every toggle, in the order they always had; no readings.
    fn default() -> Self {
        let mut places = [None; TileId::ALL.len()];
        for (at, place) in places.iter_mut().take(10).enumerate() {
            *place = u8::try_from(at).ok();
        }
        Self { places }
    }
}

impl Tiles {
    /// The tiles shown, in order.
    pub fn shown(&self) -> Vec<TileId> {
        let mut tiles: Vec<(u8, TileId)> = TileId::ALL
            .into_iter()
            .filter_map(|tile| self.places[index(tile)].map(|at| (at, tile)))
            .collect();
        tiles.sort_unstable_by_key(|(at, _)| *at);
        tiles.into_iter().map(|(_, tile)| tile).collect()
    }

    pub fn is_shown(&self, tile: TileId) -> bool {
        self.places[index(tile)].is_some()
    }

    /// Whether any of the machine's readings is a tile.
    pub fn any_reading(&self) -> bool {
        self.shown()
            .into_iter()
            .any(|t| matches!(t, TileId::Reading(_)))
    }

    /// Show `tile` last, or hide it.
    pub fn show(&mut self, tile: TileId, on: bool) {
        if self.is_shown(tile) == on {
            return;
        }
        if on {
            self.places[index(tile)] = u8::try_from(self.shown().len()).ok();
        } else {
            self.places[index(tile)] = None;
            self.set_order(&self.shown());
        }
    }

    /// Swap `tile` with the one before it.
    pub fn raise(&mut self, tile: TileId) {
        let mut tiles = self.shown();
        let Some(at) = tiles.iter().position(|t| *t == tile).filter(|at| *at > 0) else {
            return;
        };
        tiles.swap(at, at - 1);
        self.set_order(&tiles);
    }

    fn set_order(&mut self, tiles: &[TileId]) {
        for (at, tile) in tiles.iter().enumerate() {
            self.places[index(*tile)] = u8::try_from(at).ok();
        }
    }

    /// Names split by spaces; unknown ones are skipped.
    pub fn parse(text: &str) -> Self {
        let mut tiles = Self {
            places: [None; TileId::ALL.len()],
        };
        let mut at = 0_u8;
        for tile in text.split_whitespace().filter_map(TileId::from_name) {
            if tiles.places[index(tile)].is_none() {
                tiles.places[index(tile)] = Some(at);
                at = at.saturating_add(1);
            }
        }
        tiles
    }

    pub fn text(&self) -> String {
        self.shown()
            .into_iter()
            .map(TileId::name)
            .collect::<Vec<_>>()
            .join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_come_back_and_reorder() {
        let mut tiles = Tiles::default();
        assert_eq!(Tiles::parse(&tiles.text()), tiles);
        assert!(!tiles.any_reading());
        tiles.show(TileId::Reading(Device::Cpu), true);
        assert_eq!(tiles.shown().last(), Some(&TileId::Reading(Device::Cpu)));
        tiles.raise(TileId::Reading(Device::Cpu));
        assert_eq!(tiles.shown()[9], TileId::Reading(Device::Cpu));
        tiles.show(TileId::Wifi, false);
        assert_eq!(tiles.shown()[0], TileId::Bluetooth);
        assert_eq!(Tiles::parse("sundial dark-mode"), {
            let mut t = Tiles::parse("");
            t.show(TileId::DarkMode, true);
            t
        });
    }
}
