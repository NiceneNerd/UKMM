//! Probe 9 — dock layout persistence.
//!
//! The GPUI frontend persists its layout in `ui-gpui.json`. The dock state has
//! to survive a JSON round trip, and the panel registry has to be able to
//! rebuild the panels from it.

use gpui_kit::base::dock::DockAreaState;

/// Serializes a dock state to JSON and reads it back.
pub fn round_trip(state: &DockAreaState) -> Result<DockAreaState, serde_json::Error> {
    let json = serde_json::to_string(state)?;
    serde_json::from_str(&json)
}

/// Serializes a dock state to pretty JSON, the way it would be written to
/// `ui-gpui.json`.
pub fn to_json(state: &DockAreaState) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(state)
}
