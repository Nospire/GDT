//! What the Deck says about itself, and the password.
use serde_json::Value;
use std::{
    io::Write,
    net::TcpStream,
    path::Path,
    process::{Command, Stdio},
};

pub const CODEC: &str = "org.freedesktop.Platform.openh264";
pub const CODEC_BRANCH: &str = "2.5.1";
const ATOMUPD: [&str; 3] = ["com.steampowered.Atomupd1", "/com/steampowered/Atomupd1", "com.steampowered.Atomupd1"];

/// Values of UpdateStatus, in the order `atomupd-manager --help` lists them.
pub const UPDATE_SUCCESSFUL: u64 = 3;

/// A property of the SteamOS update service.
pub fn atomupd(name: &str) -> Option<Value> {
    let out = Command::new("busctl")
        .args(["--system", "--json=short", "get-property"])
        .args(ATOMUPD)
        .arg(name)
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    serde_json::from_slice::<Value>(&out.stdout).ok().map(|v| v["data"].clone())
}

pub fn atomupd_cancel() {
    let _ = Command::new("busctl").args(["--system", "call"]).args(ATOMUPD).arg("CancelUpdate").status();
}

/// The version waiting to be installed, as the service last saw it.
pub fn available_version() -> Option<String> {
    version_in(&atomupd("UpdatesAvailable")?)
}

fn version_in(updates: &Value) -> Option<String> {
    let (build, info) = updates.as_object()?.iter().next()?;
    Some(info["version"]["data"].as_str().unwrap_or(build).to_owned())
}

/// The proxy set in the update service: (address, port).
pub fn update_proxy() -> Option<(String, u16)> {
    let v = atomupd("HttpProxy")?;
    let address = v[0].as_str().filter(|a| !a.is_empty())?.to_owned();
    Some((address, v[1].as_u64()?.try_into().ok()?))
}

/// A local proxy nobody answers on: left by a run cut short, and it blocks SteamOS updates.
pub fn is_stale(proxy: &(String, u16)) -> bool {
    proxy.0 == "127.0.0.1" && TcpStream::connect(("127.0.0.1", proxy.1)).is_err()
}

/// Root shell script: set the proxy, say "ready", put the old one back once stdin closes.
/// It closes when we are done and also when we crash.
pub fn proxy_guard(port: u16, before: Option<(String, u16)>) -> String {
    let call = format!("busctl --system call {}", ATOMUPD.join(" "));
    let restore = match before {
        Some((address, port)) => format!("{call} EnableHttpProxy 'sia{{sv}}' '{}' {port} 0", address.replace('\'', "")),
        None => format!("{call} DisableHttpProxy"),
    };
    format!("trap : HUP INT TERM; {call} EnableHttpProxy 'sia{{sv}}' 127.0.0.1 {port} 0 && echo ready; cat >/dev/null; {restore}")
}

/// Flatpak can report success with the codec file missing (403 from Cisco), so look at the file.
pub fn codec_installed(root: &Path) -> bool {
    let file = format!("runtime/{CODEC}/x86_64/{CODEC_BRANCH}/active/files/extra/libopenh264.so.{CODEC_BRANCH}");
    root.join(file).metadata().is_ok_and(|m| m.len() > 1_000_000)
}

pub fn has_password() -> bool {
    Command::new("passwd")
        .arg("-S")
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).split_whitespace().nth(1) == Some("P"))
}

fn feed(command: &mut Command, input: &str) -> bool {
    let Ok(mut child) = command.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else {
        return false;
    };
    let _ = child.stdin.take().expect("piped").write_all(input.as_bytes());
    child.wait().is_ok_and(|s| s.success())
}

pub fn check_password(password: &str) -> bool {
    feed(Command::new("sudo").args(["-S", "-k", "-p", "", "true"]), &format!("{password}\n"))
}

pub fn create_password(password: &str) -> bool {
    feed(&mut Command::new("passwd"), &format!("{password}\n{password}\n"))
}

/// Same trap as in gc-setup: without Xft.dpi winit takes the Deck's screen for a 60 mm one and scales by 4.5.
pub fn fix_window_scale() {
    use std::env::var_os;
    if var_os("WINIT_X11_SCALE_FACTOR").is_some()
        || var_os("SLINT_SCALE_FACTOR").is_some()
        || var_os("WAYLAND_DISPLAY").is_some()
        || var_os("DISPLAY").is_none()
    {
        return;
    }
    let given = Command::new("xrdb")
        .arg("-query")
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).lines().any(|l| l.trim_start().starts_with("Xft.dpi:")));
    if !given {
        std::env::set_var("WINIT_X11_SCALE_FACTOR", "1");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_waiting_version() {
        let v = serde_json::json!({"20261217.1": {"version": {"type": "s", "data": "3.9.10"}}});
        assert_eq!(version_in(&v).as_deref(), Some("3.9.10"));
        assert_eq!(version_in(&serde_json::json!({})), None);
    }

    /// The guard must undo the proxy when its stdin closes, and must put a user's own proxy back.
    #[test]
    fn guard_restores_the_proxy() {
        let run = |before| {
            let script = format!("busctl() {{ echo \"$6 $8\"; }}; {}", proxy_guard(4321, before));
            let out = Command::new("sh").arg("-c").arg(script).stdin(Stdio::null()).output().unwrap();
            String::from_utf8(out.stdout).unwrap()
        };
        assert_eq!(run(None), "EnableHttpProxy 127.0.0.1\nready\nDisableHttpProxy \n");
        assert_eq!(run(Some(("10.0.0.1".into(), 80))), "EnableHttpProxy 127.0.0.1\nready\nEnableHttpProxy 10.0.0.1\n");
    }
}
