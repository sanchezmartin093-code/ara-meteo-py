use clima_core::point_in_polygon;
use wasm_bindgen::prelude::*;

/// Client-side check: returns true if (lon, lat) is inside a CAP alert polygon
/// without sending exact user GPS coordinates to the server.
#[wasm_bindgen]
pub fn is_inside_alert_polygon(lon: f64, lat: f64, polygon_json: &str) -> bool {
    let Ok(ring) = serde_json::from_str::<Vec<(f64, f64)>>(polygon_json) else {
        return false;
    };
    point_in_polygon(lon, lat, &ring)
}
