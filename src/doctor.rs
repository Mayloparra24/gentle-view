//! The `doctor` command: which platform this binary runs on, which backend
//! serves it and what that backend can do today.

use serde::Serialize;

use crate::backend::{Backend, Capability, CapabilityStatus};

/// Everything `gentle-view doctor` reports, as text or as one JSON object.
#[derive(Debug, Clone, Serialize)]
pub struct DoctorReport {
    /// Operating system name, for example `windows`.
    pub os: &'static str,
    /// CPU architecture, for example `x86_64`.
    pub arch: &'static str,
    /// Name of the active OS backend.
    pub backend: &'static str,
    /// One entry per capability, in the order `doctor` prints them.
    pub capabilities: Vec<CapabilityReport>,
}

/// Status of one OS capability.
#[derive(Debug, Clone, Serialize)]
pub struct CapabilityReport {
    /// Machine-readable capability id, for example `window_listing`.
    #[serde(rename = "name")]
    pub capability: Capability,
    /// Whether the capability works on the active backend.
    pub status: CapabilityStatus,
}

impl DoctorReport {
    /// Detect the platform and ask `backend` what it can do today.
    pub fn detect(backend: &dyn Backend) -> Self {
        Self {
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
            backend: backend.name(),
            capabilities: Capability::ALL
                .into_iter()
                .map(|capability| CapabilityReport {
                    capability,
                    status: backend.capability_status(capability),
                })
                .collect(),
        }
    }

    /// Plain-text form: platform lines, then one line per capability.
    pub fn render_text(&self) -> String {
        let mut text = format!(
            "os: {}\narch: {}\nbackend: {}\ncapabilities:\n",
            self.os, self.arch, self.backend
        );
        for report in &self.capabilities {
            text.push_str(&format!(
                "  {}: {}\n",
                report.capability.label(),
                report.status
            ));
        }
        text
    }
}
