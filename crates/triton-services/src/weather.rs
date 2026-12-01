//! The weather at one place, from Open-Meteo: read every half hour, kept on
//! disk so it shows at once after login, and its search for places by name.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use jiff::Timestamp;
use jiff::civil::{Date, DateTime};
use serde::Deserialize;
use tokio::sync::mpsc;
use tokio::time::Instant;
use tracing::warn;

use crate::model::{Command, DayWeather, HourWeather, Place, Places, Update, Weather, WeatherNow};
use crate::runtime::Sink;
use crate::web;

const EVERY: Duration = Duration::from_secs(30 * 60);
const RETRY: Duration = Duration::from_secs(60);

#[derive(Deserialize)]
struct Forecast {
    current: Current,
    hourly: Hourly,
    daily: Daily,
}

#[derive(Deserialize)]
struct Current {
    temperature_2m: f64,
    relative_humidity_2m: f64,
    apparent_temperature: f64,
    is_day: u8,
    weather_code: u8,
    wind_speed_10m: f64,
    wind_direction_10m: f64,
    #[serde(default)]
    uv_index: Option<f64>,
}

#[derive(Deserialize)]
struct Hourly {
    time: Vec<String>,
    temperature_2m: Vec<Option<f64>>,
    weather_code: Vec<Option<u8>>,
    is_day: Vec<Option<u8>>,
    precipitation_probability: Vec<Option<f64>>,
}

#[derive(Deserialize)]
struct Daily {
    time: Vec<String>,
    weather_code: Vec<Option<u8>>,
    temperature_2m_max: Vec<Option<f64>>,
    temperature_2m_min: Vec<Option<f64>>,
    precipitation_probability_max: Vec<Option<f64>>,
    sunrise: Vec<Option<String>>,
    sunset: Vec<Option<String>>,
}

/// Tenths of a degree.
fn tenths(degrees: f64) -> i16 {
    (degrees * 10.0).round() as i16
}

fn whole(value: f64) -> u16 {
    value.round().clamp(0.0, f64::from(u16::MAX)) as u16
}

fn percent(value: Option<f64>) -> u8 {
    value.map_or(0, |v| v.round().clamp(0.0, 100.0) as u8)
}

fn read(text: &str, place: &Place, fetched: Timestamp) -> Option<Weather> {
    let forecast: Forecast = serde_json::from_str(text).ok()?;
    let now = forecast.current;
    let hourly = forecast.hourly;
    let hours = hourly
        .time
        .iter()
        .enumerate()
        .filter_map(|(at, time)| {
            Some(HourWeather {
                at: time.parse::<DateTime>().ok()?,
                temperature: tenths((*hourly.temperature_2m.get(at)?)?),
                code: (*hourly.weather_code.get(at)?)?,
                day: hourly.is_day.get(at).copied().flatten() != Some(0),
                rain: percent(hourly.precipitation_probability.get(at).copied().flatten()),
            })
        })
        .collect();
    let daily = forecast.daily;
    let clock = |list: &[Option<String>], at: usize| {
        let said = list.get(at)?.as_deref()?;
        Some(said.parse::<DateTime>().ok()?.time())
    };
    let days = daily
        .time
        .iter()
        .enumerate()
        .filter_map(|(at, date)| {
            Some(DayWeather {
                date: date.parse::<Date>().ok()?,
                code: (*daily.weather_code.get(at)?)?,
                high: tenths((*daily.temperature_2m_max.get(at)?)?),
                low: tenths((*daily.temperature_2m_min.get(at)?)?),
                rain: percent(
                    daily
                        .precipitation_probability_max
                        .get(at)
                        .copied()
                        .flatten(),
                ),
                sunrise: clock(&daily.sunrise, at),
                sunset: clock(&daily.sunset, at),
            })
        })
        .collect();
    Some(Weather {
        place: place.clone(),
        fetched,
        now: WeatherNow {
            temperature: tenths(now.temperature_2m),
            feels: tenths(now.apparent_temperature),
            humidity: percent(Some(now.relative_humidity_2m)),
            wind: whole(now.wind_speed_10m),
            wind_from: whole(now.wind_direction_10m),
            uv: now
                .uv_index
                .map_or(0, |uv| uv.round().clamp(0.0, 20.0) as u8),
            code: now.weather_code,
            day: now.is_day != 0,
        },
        hours,
        days,
    })
}

/// A place's position, to about a kilometre: all the forecast needs, and no
/// more than Open-Meteo is told.
fn position(place: &Place) -> (String, String) {
    let degrees = |value: i32| format!("{:.2}", f64::from(value) / 1e4);
    (degrees(place.latitude), degrees(place.longitude))
}

fn forecast_url(base: &str, place: &Place) -> String {
    let (latitude, longitude) = position(place);
    format!(
        "{base}/v1/forecast?latitude={latitude}&longitude={longitude}&timezone=auto&forecast_days=7\
         &current=temperature_2m,relative_humidity_2m,apparent_temperature,is_day,weather_code,\
         wind_speed_10m,wind_direction_10m,uv_index\
         &hourly=temperature_2m,weather_code,is_day,precipitation_probability&forecast_hours=9\
         &daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max,\
         sunrise,sunset"
    )
}

fn search_url(base: &str, query: &str) -> String {
    let encoded: String = query
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    format!("{base}/v1/search?name={encoded}&count=6&language=en&format=json")
}

fn places(text: &str) -> Option<Vec<Place>> {
    #[derive(Deserialize)]
    struct Found {
        #[serde(default)]
        results: Vec<Hit>,
    }
    #[derive(Deserialize)]
    struct Hit {
        name: String,
        latitude: f64,
        longitude: f64,
        #[serde(default)]
        country: Option<String>,
        #[serde(default)]
        admin1: Option<String>,
    }
    let found: Found = serde_json::from_str(text).ok()?;
    Some(
        found
            .results
            .into_iter()
            .map(|hit| {
                let region: Vec<String> = [hit.admin1, hit.country]
                    .into_iter()
                    .flatten()
                    .filter(|part| *part != hit.name)
                    .collect();
                Place {
                    region: region.join(", "),
                    name: hit.name,
                    latitude: (hit.latitude * 1e4).round() as i32,
                    longitude: (hit.longitude * 1e4).round() as i32,
                }
            })
            .collect(),
    )
}

fn copy_of(dir: &Path, place: &Place) -> PathBuf {
    let (latitude, longitude) = position(place);
    web::cache_file(dir, &format!("{latitude},{longitude}"), "json")
}

fn kept(dir: &Path, place: &Place) -> Option<Weather> {
    let file = copy_of(dir, place);
    let fetched = std::fs::metadata(&file).ok()?.modified().ok()?;
    let text = std::fs::read_to_string(file).ok()?;
    read(&text, place, Timestamp::try_from(fetched).ok()?)
}

/// Where Open-Meteo is. Tests answer in its place.
#[derive(Debug, Clone)]
pub struct WeatherSource {
    pub forecast: String,
    pub search: String,
}

impl Default for WeatherSource {
    fn default() -> Self {
        Self {
            forecast: "https://api.open-meteo.com".to_owned(),
            search: "https://geocoding-api.open-meteo.com".to_owned(),
        }
    }
}

pub(crate) async fn run(
    curl: PathBuf,
    source: WeatherSource,
    dir: Option<PathBuf>,
    mut commands: mpsc::Receiver<Command>,
    sink: Sink,
) {
    let mut place: Option<Place> = None;
    let mut again = Instant::now();
    loop {
        let due = tokio::select! {
            command = commands.recv() => match command {
                Some(Command::SetWeather(new)) => {
                    place = new;
                    if let Some(dir) = &dir {
                        let held: BTreeSet<PathBuf> =
                            place.iter().map(|p| copy_of(dir, p)).collect();
                        web::forget_others(dir, &held, "json");
                    }
                    let known = place
                        .as_ref()
                        .and_then(|p| kept(dir.as_deref()?, p));
                    sink.update(Update::Weather(known));
                    true
                }
                Some(Command::SearchPlaces(query)) => {
                    let found = web::fetch(&curl, &search_url(&source.search, &query))
                        .await
                        .ok()
                        .and_then(|text| places(&text));
                    sink.update(Update::Places(Some(Places { query, found })));
                    false
                }
                // Only `RefreshWeather` is routed here besides.
                Some(_) => true,
                None => return,
            },
            () = tokio::time::sleep_until(again), if place.is_some() => true,
        };
        let Some(wanted) = place.as_ref().filter(|_| due) else {
            continue;
        };
        let text = web::fetch(&curl, &forecast_url(&source.forecast, wanted))
            .await
            .ok();
        let weather = text
            .as_deref()
            .and_then(|text| read(text, wanted, Timestamp::now()));
        again = Instant::now() + if weather.is_some() { EVERY } else { RETRY };
        let Some(weather) = weather else {
            continue;
        };
        if let (Some(dir), Some(text)) = (&dir, text)
            && let Err(err) = web::keep(&copy_of(dir, wanted), &text)
        {
            warn!(%err, "could not keep the weather");
        }
        sink.update(Update::Weather(Some(weather)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home() -> Place {
        Place {
            name: "Home".to_owned(),
            region: String::new(),
            latitude: 129_716,
            longitude: -775_946,
        }
    }

    #[test]
    fn a_forecast_is_read_and_gaps_are_left_out() {
        let text = r#"{
          "current": {"temperature_2m": 21.46, "relative_humidity_2m": 62,
            "apparent_temperature": -0.04, "is_day": 0, "weather_code": 61,
            "wind_speed_10m": 11.6, "wind_direction_10m": 225, "uv_index": 0.4},
          "hourly": {"time": ["2026-12-01T09:00", "2026-12-01T10:00"],
            "temperature_2m": [21.0, null], "weather_code": [61, 3],
            "is_day": [1, 1], "precipitation_probability": [40, null]},
          "daily": {"time": ["2026-12-01"], "weather_code": [61],
            "temperature_2m_max": [26.5], "temperature_2m_min": [17.2],
            "precipitation_probability_max": [80],
            "sunrise": ["2026-12-01T06:28"], "sunset": ["2026-12-01T17:51"]}
        }"#;
        let weather = read(text, &home(), Timestamp::UNIX_EPOCH).expect("a forecast");
        assert_eq!((weather.now.temperature, weather.now.feels), (215, 0));
        assert_eq!((weather.now.wind, weather.now.day), (12, false));
        assert_eq!(weather.hours.len(), 1);
        assert_eq!(weather.days[0].sunset.map(|t| t.hour()), Some(17));
        assert!(read("<html>", &home(), Timestamp::UNIX_EPOCH).is_none());
    }

    #[test]
    fn only_a_rough_position_and_an_escaped_name_are_sent() {
        let url = forecast_url("http://x", &home());
        assert!(url.contains("latitude=12.97&longitude=-77.59&"), "{url}");
        assert_eq!(
            search_url("http://x", "São Paulo"),
            "http://x/v1/search?name=S%C3%A3o%20Paulo&count=6&language=en&format=json"
        );
        let found = places(
            r#"{"results":[{"name":"Goa","latitude":15.3,"longitude":74.1,
            "admin1":"Goa","country":"India"}]}"#,
        );
        assert_eq!(found.expect("places")[0].region, "India");
    }
}
