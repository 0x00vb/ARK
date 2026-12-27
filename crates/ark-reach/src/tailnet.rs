//! The computers on the person's Tailscale network that are on (ADR 0164). One
//! `tailscale status --json` on this computer, read and dropped; nothing there is changed.

use std::path::PathBuf;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

use crate::target::Target;

const MOST: usize = 50;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Peer {
    pub name: String,
    /// What to type in Add a computer: its MagicDNS name, else its first address.
    pub address: String,
    /// `macOS`, `linux`, `windows`, as Tailscale says it.
    pub system: String,
}

/// Where the installers put the program on `os` (`std::env::consts::OS`). `PATH` is searched
/// before these.
fn installed(os: &str, var: impl Fn(&str) -> Option<String>) -> Vec<PathBuf> {
    match os {
        "macos" => vec![
            "/Applications/Tailscale.app/Contents/MacOS/Tailscale".into(),
            "/opt/homebrew/bin/tailscale".into(),
            "/usr/local/bin/tailscale".into(),
        ],
        "windows" => ["ProgramFiles", "ProgramFiles(x86)"]
            .into_iter()
            .filter_map(var)
            .map(|root| PathBuf::from(root).join("Tailscale").join("tailscale.exe"))
            .collect(),
        _ => vec![
            "/usr/bin/tailscale".into(),
            "/usr/local/bin/tailscale".into(),
        ],
    }
}

/// The other computers of the tailnet that are on. Empty without Tailscale, or when it does
/// not answer within five seconds.
pub async fn computers() -> Vec<Peer> {
    let program = ark_os::find::program("tailscale").or_else(|| {
        installed(std::env::consts::OS, |k| std::env::var(k).ok())
            .into_iter()
            .find(|p| p.is_file())
    });
    let Some(program) = program else {
        return Vec::new();
    };
    let mut command = ark_os::process::command(&program);
    command
        .args(["status", "--json"])
        // The macOS app's own binary is the app unless told otherwise.
        .env("TAILSCALE_BE_CLI", "1")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    match tokio::time::timeout(Duration::from_secs(5), command.output()).await {
        Ok(Ok(out)) if out.status.success() => peers(&out.stdout),
        _ => Vec::new(),
    }
}

fn peers(status: &[u8]) -> Vec<Peer> {
    let status: Value = serde_json::from_slice(status).unwrap_or_default();
    if status["BackendState"] != "Running" {
        return Vec::new();
    }
    let mut out: Vec<Peer> = status["Peer"]
        .as_object()
        .into_iter()
        .flat_map(|all| all.values())
        .filter_map(|p| {
            if p["Online"] != true {
                return None;
            }
            let system = p["OS"].as_str().unwrap_or("");
            if ["ios", "android", "tvos"].contains(&system.to_ascii_lowercase().as_str()) {
                return None;
            }
            let dns = p["DNSName"].as_str().unwrap_or("").trim_end_matches('.');
            let address = if dns.is_empty() {
                p["TailscaleIPs"][0].as_str()?
            } else {
                dns
            };
            // Only what `ssh` may be given.
            Target::parse(address).ok()?;
            let name = match dns.split('.').next() {
                Some(label) if !label.is_empty() => label,
                _ => p["HostName"].as_str().unwrap_or(address),
            };
            Some(Peer {
                name: name.chars().filter(|c| !c.is_control()).take(64).collect(),
                address: address.to_string(),
                system: system.chars().take(16).collect(),
            })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out.truncate(MOST);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_the_computers_that_are_on() {
        let status = serde_json::json!({
            "BackendState": "Running",
            "Self": { "DNSName": "me.example.ts.net.", "Online": true, "OS": "macOS" },
            "Peer": {
                "a": { "DNSName": "box.example.ts.net.", "Online": true, "OS": "linux" },
                "b": { "HostName": "pc", "DNSName": "", "TailscaleIPs": ["100.64.0.7"], "Online": true, "OS": "windows" },
                "c": { "DNSName": "asleep.example.ts.net.", "Online": false, "OS": "linux" },
                "d": { "DNSName": "phone.example.ts.net.", "Online": true, "OS": "iOS" },
                "e": { "DNSName": "-oProxyCommand=x", "Online": true, "OS": "linux" },
            }
        });
        let found = peers(status.to_string().as_bytes());
        let shown: Vec<(&str, &str, &str)> = found
            .iter()
            .map(|p| (p.name.as_str(), p.address.as_str(), p.system.as_str()))
            .collect();
        assert_eq!(
            shown,
            [
                ("box", "box.example.ts.net", "linux"),
                ("pc", "100.64.0.7", "windows")
            ]
        );
        assert!(peers(br#"{"BackendState":"Stopped","Peer":{}}"#).is_empty());
        assert!(peers(b"not json").is_empty());
    }

    #[test]
    fn knows_where_each_system_installs_the_program() {
        let var = |k: &str| (k == "ProgramFiles").then(|| r"C:\Program Files".to_string());
        assert_eq!(
            installed("windows", var),
            [PathBuf::from(r"C:\Program Files")
                .join("Tailscale")
                .join("tailscale.exe")]
        );
        assert!(installed("windows", |_| None).is_empty());
        assert!(installed("macos", var)[0].ends_with("Tailscale.app/Contents/MacOS/Tailscale"));
        assert_eq!(
            installed("linux", var)[0],
            PathBuf::from("/usr/bin/tailscale")
        );
    }
}
