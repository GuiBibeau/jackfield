//! geo family: geo_distance (haversine), coord_validate.

use super::{arg_f64, arg_str_opt};
use crate::exec::ExecError;
use serde_json::{json, Value};

const EARTH_RADIUS_KM: f64 = 6371.0088;
const KM_TO_MI: f64 = 0.621371192;

pub fn distance(args: &Value) -> Result<Value, ExecError> {
    let lat1 = arg_f64(args, "lat1")?;
    let lon1 = arg_f64(args, "lon1")?;
    let lat2 = arg_f64(args, "lat2")?;
    let lon2 = arg_f64(args, "lon2")?;
    for (name, lat) in [("lat1", lat1), ("lat2", lat2)] {
        if !(-90.0..=90.0).contains(&lat) {
            return Err(ExecError::execution(format!("{} must be in -90..=90", name)));
        }
    }
    for (name, lon) in [("lon1", lon1), ("lon2", lon2)] {
        if !(-180.0..=180.0).contains(&lon) {
            return Err(ExecError::execution(format!("{} must be in -180..=180", name)));
        }
    }
    let unit = arg_str_opt(args, "unit").unwrap_or("km");
    let (p1, p2) = (lat1.to_radians(), lat2.to_radians());
    let dp = (lat2 - lat1).to_radians();
    let dl = (lon2 - lon1).to_radians();
    let a = (dp / 2.0).sin().powi(2) + p1.cos() * p2.cos() * (dl / 2.0).sin().powi(2);
    let km = EARTH_RADIUS_KM * 2.0 * a.sqrt().atan2((1.0 - a).sqrt());
    let distance = match unit {
        "km" => km,
        "mi" => km * KM_TO_MI,
        other => {
            return Err(ExecError::execution(format!(
                "unit must be 'km' or 'mi', got '{}'",
                other
            )))
        }
    };
    Ok(json!({
        "distance": (distance * 1000.0).round() / 1000.0,
        "unit": unit,
    }))
}

pub fn coord_validate(args: &Value) -> Result<Value, ExecError> {
    let lat = arg_f64(args, "lat")?;
    let lon = arg_f64(args, "lon")?;
    let valid = (-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon);
    Ok(json!({
        "valid": valid,
        "hemisphere_ns": if lat >= 0.0 { "N" } else { "S" },
        "hemisphere_ew": if lon >= 0.0 { "E" } else { "W" },
    }))
}
