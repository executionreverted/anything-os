//! Weather for the bar from api.open-meteo.com (no key). The place comes from
//! `~/.config/os/settings.json`: `"weather_location": {"name": "Istanbul", "lat": 41.01, "lon": 28.97}`
//! (the user or the agent sets it); without it the module is hidden. Refreshes every 15 minutes and
//! when the place changes; a failed fetch keeps the last good reading (retried after 2 minutes).
use super::Hub;
use serde_json::Value;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub name: String,
    pub lat: f64,
    pub lon: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hour {
    pub hour: u32,
    pub temp: f32,
    pub code: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Weather {
    pub place: String,
    pub temp: f32,
    pub code: u32,
    pub day: bool,
    pub hours: Vec<Hour>,
    /// Local time of the reading ("14:05").
    pub at: String,
}

/// What a WMO weather code looks like, coarsely.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sky {
    Clear,
    Partly,
    Cloudy,
    Fog,
    Rain,
    Snow,
    Storm,
}

pub fn sky(code: u32) -> Sky {
    match code {
        0 => Sky::Clear,
        1 | 2 => Sky::Partly,
        3 => Sky::Cloudy,
        45 | 48 => Sky::Fog,
        51..=67 | 80..=82 => Sky::Rain,
        71..=77 | 85 | 86 => Sky::Snow,
        95..=99 => Sky::Storm,
        _ => Sky::Cloudy,
    }
}

pub fn place(settings: &Value) -> Option<Place> {
    let w = &settings["weather_location"];
    let (lat, lon) = (w["lat"].as_f64()?, w["lon"].as_f64()?);
    ((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon))
        .then(|| Place { name: w["name"].as_str().unwrap_or("").trim().to_string(), lat, lon })
}

fn settings() -> Value {
    let path = crate::home_dir().join(".config/os/settings.json");
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
}

/// Reads an open-meteo forecast response (current + 12 hourly values).
pub fn parse(v: &Value, place: &str, at: String) -> Option<Weather> {
    let cur = &v["current"];
    let hourly = &v["hourly"];
    let times = hourly["time"].as_array()?;
    let temps = hourly["temperature_2m"].as_array()?;
    let codes = hourly["weather_code"].as_array()?;
    let hours = times
        .iter()
        .zip(temps)
        .zip(codes)
        .filter_map(|((t, temp), code)| {
            let hour = t.as_str()?.split('T').nth(1)?.get(..2)?.parse().ok()?;
            Some(Hour { hour, temp: temp.as_f64()? as f32, code: code.as_u64()? as u32 })
        })
        .take(12)
        .collect();
    Some(Weather {
        place: place.to_string(),
        temp: cur["temperature_2m"].as_f64()? as f32,
        code: cur["weather_code"].as_u64()? as u32,
        day: cur["is_day"].as_u64().map_or(true, |d| d == 1),
        hours,
        at,
    })
}

fn fetch(p: &Place) -> Option<Weather> {
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={:.4}&longitude={:.4}&current=temperature_2m,weather_code,is_day\
         &hourly=temperature_2m,weather_code&forecast_hours=12&timezone=auto",
        p.lat, p.lon
    );
    let body = ureq::get(&url).timeout(Duration::from_secs(15)).call().ok()?.into_string().ok()?;
    let v: Value = serde_json::from_str(&body).ok()?;
    parse(&v, &p.name, chrono::Local::now().format("%H:%M").to_string())
}

pub fn start(hub: Hub) {
    std::thread::spawn(move || {
        let mut last: Option<Place> = None;
        let mut next_at = Instant::now();
        loop {
            let now = place(&settings());
            if now != last {
                next_at = Instant::now();
                if now.is_none() {
                    hub.update(|s| s.weather.take().is_some());
                }
                last = now.clone();
            }
            if let Some(p) = now.filter(|_| Instant::now() >= next_at) {
                match fetch(&p) {
                    Some(w) => {
                        next_at = Instant::now() + Duration::from_secs(15 * 60);
                        hub.update(|s| {
                            let changed = s.weather.as_ref() != Some(&w);
                            s.weather = Some(w);
                            changed
                        });
                    }
                    None => next_at = Instant::now() + Duration::from_secs(120),
                }
            }
            std::thread::sleep(Duration::from_secs(30));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn place_setting() {
        let s = json!({ "weather_location": { "name": "İzmir", "lat": 38.42, "lon": 27.14 } });
        assert_eq!(place(&s), Some(Place { name: "İzmir".into(), lat: 38.42, lon: 27.14 }));
        assert_eq!(place(&json!({ "weather_location": { "lat": 99.0, "lon": 0.0 } })), None);
        assert_eq!(place(&json!({})), None);
    }

    #[test]
    fn forecast() {
        let v = json!({
            "current": { "temperature_2m": 11.4, "weather_code": 61, "is_day": 0 },
            "hourly": { "time": ["2026-12-03T14:00", "2026-12-03T15:00"], "temperature_2m": [11.0, 10.2], "weather_code": [61, 3] }
        });
        let w = parse(&v, "X", "14:05".into()).unwrap();
        assert_eq!((w.temp, w.code, w.day), (11.4, 61, false));
        assert_eq!(w.hours, vec![Hour { hour: 14, temp: 11.0, code: 61 }, Hour { hour: 15, temp: 10.2, code: 3 }]);
        assert_eq!(sky(61), Sky::Rain);
        assert_eq!(sky(2), Sky::Partly);
    }
}
