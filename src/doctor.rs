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
    /// Transport of the MCP server an agent reaches these capabilities with,
    /// as tools: `gentle-view mcp` speaks it over stdio.
    pub mcp_server: &'static str,
    /// One entry per capability, in the order `doctor` prints them.
    pub capabilities: Vec<CapabilityReport>,
    /// What the reported statuses establish, independent of the current session.
    pub scope: &'static str,
}

/// Status of one OS capability.
#[derive(Debug, Clone, Serialize)]
pub struct CapabilityReport {
    /// Machine-readable capability id, for example `window_listing`.
    #[serde(rename = "name")]
    pub capability: Capability,
    /// Whether the active backend implements this capability.
    pub status: CapabilityStatus,
    /// How to proceed given the backend's support.
    pub next_step: &'static str,
}

fn next_step(capability: Capability, status: CapabilityStatus) -> &'static str {
    if status == CapabilityStatus::NotImplementedYet {
        return "Unsupported on this backend. Run gentle-view on an interactive Windows desktop.";
    }
    match capability {
        Capability::WindowListing => {
            "Run `gentle-view windows` on the interactive desktop to find the target id."
        }
        Capability::Launch => "Check the program path and run `gentle-view launch -- <program>`.",
        Capability::WindowControl => {
            "Use the current window id for `gentle-view focus <id>` or `resize`."
        }
        Capability::Capture => {
            "Restore a minimized window before running `gentle-view screenshot <id>`."
        }
        Capability::Input => {
            "For foreground input, keep the target uncovered and leave the desktop alone."
        }
        Capability::Accessibility => {
            "Run `gentle-view tree <id>` to check which controls the app exposes."
        }
    }
}

impl DoctorReport {
    /// Detect the platform and ask `backend` what it can do today.
    pub fn detect<B: Backend + ?Sized>(backend: &B) -> Self {
        Self {
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
            backend: backend.name(),
            mcp_server: "stdio",
            capabilities: Capability::ALL
                .into_iter()
                .map(|capability| {
                    let status = backend.capability_status(capability);
                    CapabilityReport {
                        capability,
                        status,
                        next_step: next_step(capability, status),
                    }
                })
                .collect(),
            scope: "Backend support only; desktop session and target window not checked.",
        }
    }

    /// Keep the platform and status lines together before the guidance.
    pub fn render_text(&self) -> String {
        let mut text = format!(
            "os: {}\narch: {}\nbackend: {}\nmcp_server: {}\ncapabilities:\n",
            self.os, self.arch, self.backend, self.mcp_server
        );
        for report in &self.capabilities {
            text.push_str(&format!(
                "  {}: {}\n",
                report.capability.label(),
                report.status
            ));
        }
        text.push_str(&format!("scope: {}\nnext steps:\n", self.scope));
        for report in &self.capabilities {
            text.push_str(&format!(
                "  {}: {}\n",
                report.capability.label(),
                report.next_step
            ));
        }
        text
    }
}
