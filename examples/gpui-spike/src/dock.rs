//! Probe 9: JSON persistence for dock layouts and panel reconstruction.

use gpui_kit::base::dock::DockAreaState;

pub fn round_trip(state: &DockAreaState) -> Result<DockAreaState, serde_json::Error> {
    let json = serde_json::to_string(state)?;
    serde_json::from_str(&json)
}

pub fn to_json(state: &DockAreaState) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(state)
}
