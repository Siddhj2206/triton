//! The weather as the shell shows it: what was asked for, in which units, and
//! the words and glyphs for what came back.

use std::time::Duration;

use jiff::Timestamp;
use triton_design::icon::Icon;
use triton_design::metric::weather as m;
use triton_services::{Place, Weather};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Units {
    /// What the locale measures in.
    #[default]
    Region,
    Celsius,
    Fahrenheit,
}

impl Units {
    fn name(self) -> &'static str {
        match self {
            Self::Region => "region",
            Self::Celsius => "celsius",
            Self::Fahrenheit => "fahrenheit",
        }
    }
}

/// What Settings holds about the weather.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeatherPrefs {
    pub show: bool,
    /// The place follows the machine.
    pub automatic: bool,
    pub place: Option<Place>,
    pub units: Units,
}

impl Default for WeatherPrefs {
    fn default() -> Self {
        Self {
            show: true,
            automatic: false,
            place: None,
            units: Units::default(),
        }
    }
}

impl WeatherPrefs {
    /// The place to ask the service about.
    pub fn wanted(&self) -> Option<Place> {
        self.place.clone().filter(|_| self.show)
    }

    pub fn parse(text: &str) -> Self {
        let mut prefs = Self::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            match key {
                "show" => prefs.show = value != "off",
                "automatic" => prefs.automatic = value == "on",
                "units" => {
                    prefs.units = [Units::Celsius, Units::Fahrenheit]
                        .into_iter()
                        .find(|u| u.name() == value)
                        .unwrap_or_default();
                }
                "place" => prefs.place = place(value),
                _ => {}
            }
        }
        prefs
    }

    pub fn write(&self) -> String {
        let on = |on: bool| if on { "on" } else { "off" };
        let mut text = format!(
            "show={}\nautomatic={}\nunits={}\n",
            on(self.show),
            on(self.automatic),
            self.units.name()
        );
        if let Some(place) = &self.place {
            let clean = |s: &str| s.replace(['\t', '\n'], " ");
            text.push_str(&format!(
                "place={}\t{}\t{}\t{}\n",
                place.latitude,
                place.longitude,
                clean(&place.name),
                clean(&place.region)
            ));
        }
        text
    }
}

fn place(value: &str) -> Option<Place> {
    let mut parts = value.split('\t');
    Some(Place {
        latitude: parts.next()?.parse().ok()?,
        longitude: parts.next()?.parse().ok()?,
        name: parts.next()?.to_owned(),
        region: parts.next().unwrap_or_default().to_owned(),
    })
}

/// Whether temperatures are shown in Fahrenheit, and wind in miles.
pub fn imperial(units: Units, region_imperial: bool) -> bool {
    match units {
        Units::Region => region_imperial,
        Units::Celsius => false,
        Units::Fahrenheit => true,
    }
}

/// `21°`, from tenths of a degree Celsius.
pub fn degrees(tenths: i16, imperial: bool) -> String {
    let celsius = f64::from(tenths) / 10.0;
    let shown = if imperial {
        celsius * 9.0 / 5.0 + 32.0
    } else {
        celsius
    };
    // Not `-0°`.
    format!("{}°", shown.round() as i32)
}

/// `12 km/h SW`.
pub fn wind(kmh: u16, from: u16, imperial: bool) -> String {
    const POINTS: [&str; 8] = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"];
    let point = POINTS[(usize::from(from % 360) * 8 + 180) / 360 % 8];
    if imperial {
        format!("{} mph {point}", (f64::from(kmh) * 0.621_371).round())
    } else {
        format!("{kmh} km/h {point}")
    }
}

/// The glyph and the words for a WMO weather code.
pub fn condition(code: u8, day: bool) -> (Icon, &'static str) {
    let sky = if day { Icon::Sunny } else { Icon::Bedtime };
    let cloudy = if day {
        Icon::PartlyCloudyDay
    } else {
        Icon::PartlyCloudyNight
    };
    match code {
        0 => (sky, "Clear"),
        1 => (sky, "Mostly clear"),
        2 => (cloudy, "Partly cloudy"),
        45 | 48 => (Icon::Foggy, "Fog"),
        51..=55 => (Icon::Rainy, "Drizzle"),
        56 | 57 | 66 | 67 => (Icon::Rainy, "Freezing rain"),
        61 | 63 => (Icon::Rainy, "Rain"),
        65 => (Icon::Rainy, "Heavy rain"),
        71 | 73 | 77 => (Icon::WeatherSnowy, "Snow"),
        75 => (Icon::WeatherSnowy, "Heavy snow"),
        80 | 81 => (Icon::Rainy, "Showers"),
        82 => (Icon::Rainy, "Heavy showers"),
        85 => (Icon::WeatherSnowy, "Snow showers"),
        86 => (Icon::WeatherSnowy, "Heavy snow showers"),
        95..=99 => (Icon::Thunderstorm, "Thunderstorm"),
        _ => (Icon::Cloud, "Overcast"),
    }
}

/// Weather worth a second look: thunder, or snow coming down hard.
pub fn severe(code: u8) -> bool {
    matches!(code, 75 | 86 | 95..=99)
}

/// How long ago the weather was read.
pub fn age(weather: &Weather, now: Timestamp) -> Duration {
    let seconds = now.as_second().saturating_sub(weather.fetched.as_second());
    Duration::from_secs(u64::try_from(seconds).unwrap_or(0))
}

/// Too old to take at its word.
pub fn stale(weather: &Weather, now: Timestamp) -> bool {
    age(weather, now).as_secs() > m::STALE_HOURS as u64 * 3600
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choices_survive_a_restart() {
        let prefs = WeatherPrefs {
            show: true,
            automatic: true,
            place: Some(Place {
                name: "St. John's".to_owned(),
                region: "Newfoundland, Canada".to_owned(),
                latitude: 475_600,
                longitude: -527_100,
            }),
            units: Units::Fahrenheit,
        };
        assert_eq!(WeatherPrefs::parse(&prefs.write()), prefs);
        assert_eq!(WeatherPrefs::parse(""), WeatherPrefs::default());
    }

    #[test]
    fn degrees_and_wind_follow_the_units() {
        assert_eq!(degrees(214, false), "21°");
        assert_eq!(degrees(-2, false), "0°");
        assert_eq!(degrees(214, true), "71°");
        assert_eq!(wind(12, 225, false), "12 km/h SW");
        assert_eq!(wind(10, 350, true), "6 mph N");
    }
}
