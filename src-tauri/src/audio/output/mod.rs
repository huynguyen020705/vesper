//! Windows WASAPI output backend and hot-unplug device monitoring.

pub mod device_monitor;
pub mod wasapi_out;

use serde::{Deserialize, Serialize};

use crate::audio::types::{OutputMode, StreamFormatDescriptor};

/// Metadata describing an active Windows render endpoint (DAC / USB Audio / Speakers).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioDeviceInfo {
    pub id: String,
    pub name: String,
    pub description: String,
    pub is_default: bool,
    pub supported_exclusive_rates: Vec<u32>,
    pub mix_rate: u32,
    pub mix_channels: u16,
}

/// Result of format negotiation with a WASAPI endpoint.
#[derive(Debug, Clone)]
pub struct NegotiatedFormat {
    pub device_id: String,
    pub device_name: String,
    pub actual_mode: OutputMode,
    pub wire: StreamFormatDescriptor,
    pub wave_format: wasapi::WaveFormat,
    /// Optional human-readable fallback notice (e.g., Exclusive busy → Shared fallback).
    pub notice: Option<String>,
}

/// Reason why the real-time WASAPI render loop exited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamExitReason {
    /// Clean stop requested by engine.
    Stopped,
    /// Sample rate, bit depth, device, or output mode changed and requires re-initialization.
    Reconfigure,
    /// Endpoint invalidated or physically disconnected (USB DAC hot-unplug).
    DeviceLost { device_id: String, reason: String },
    /// Fatal output stream error.
    Error(String),
}
