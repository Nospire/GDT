//! A temporary tunnel: a session from the Geekcom server plus a local sing-box.
//! Dropping it closes both.
use crate::jobs::{Ctx, Fail};
use base64::Engine;
use reqwest::{blocking::Client, Url};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    process::{Child, Command, Stdio},
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};

const SERVER: &str = "https://gdt.geekcom.org/api/session";

pub struct Tunnel {
    pub port: u16,
    pub success: bool,
    session: String,
    sing_box: Option<Child>,
    _heartbeat: mpsc::Sender<()>,
}

fn client() -> Client {
    Client::builder().timeout(Duration::from_secs(30)).build().expect("http client")
}

impl Tunnel {
    pub fn open(ctx: &Arc<Ctx>, action: &str) -> Result<Tunnel, Fail> {
        let reply: Value = client()
            .post(format!("{SERVER}/start"))
            .json(&json!({"client_type": "gdt", "action": action}))
            .send()
            .and_then(|r| r.error_for_status())
            .and_then(|r| r.json())
            .map_err(|e| {
                ctx.log(&e.to_string());
                Fail::say("Нет связи с сервером Geekcom. Проверьте интернет", "Cannot reach the Geekcom server. Check your internet")
            })?;
        let session = reply["session_id"].as_str().unwrap_or_default().to_owned();
        let port = TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .map_err(|e| Fail::internal(ctx, e))?
            .port();

        let (tx, rx) = mpsc::channel();
        let beat = format!("{SERVER}/{session}/heartbeat");
        std::thread::spawn(move || {
            while rx.recv_timeout(Duration::from_secs(600)) == Err(mpsc::RecvTimeoutError::Timeout) {
                let _ = client().post(&beat).send();
            }
        });
        // From here on every early return drops the tunnel and closes the session.
        let mut tunnel = Tunnel { port, success: false, session, sing_box: None, _heartbeat: tx };

        let config = config(reply["mihomo_config"].as_str().unwrap_or_default(), port)
            .ok_or_else(|| Fail::say("Сервер Geekcom не дал туннель. Попробуйте позже", "The Geekcom server gave no tunnel. Try again later"))?;
        let binary = std::env::current_exe()
            .map_err(|e| Fail::internal(ctx, e))?
            .with_file_name("sing-box");
        // setpriv: sing-box must not outlive us if we crash.
        let mut child = Command::new("setpriv")
            .args(["--pdeathsig", "TERM"])
            .arg(binary)
            .args(["run", "--disable-color", "-c", "stdin"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| Fail::internal(ctx, e))?;
        let written = child.stdin.take().expect("piped").write_all(config.to_string().as_bytes());
        let (complaints, log) = (child.stderr.take().expect("piped"), ctx.clone());
        std::thread::spawn(move || {
            for line in BufReader::new(complaints).lines().map_while(Result::ok) {
                log.log(&format!("sing-box: {line}"));
            }
        });
        tunnel.sing_box = Some(child);
        written.map_err(|e| Fail::internal(ctx, e))?;

        tunnel.wait_until_open(ctx)?;
        ctx.say("Туннель открыт", "Tunnel is open");
        Ok(tunnel)
    }

    /// Open means a real request went through, not that the process started.
    fn wait_until_open(&mut self, ctx: &Ctx) -> Result<(), Fail> {
        let through = Client::builder()
            .proxy(reqwest::Proxy::all(self.url()).map_err(|e| Fail::internal(ctx, e))?)
            .timeout(Duration::from_secs(8))
            .build()
            .map_err(|e| Fail::internal(ctx, e))?;
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(30) {
            ctx.check_cancelled()?;
            if through.get("https://dl.flathub.org/repo/flathub.flatpakrepo").send().is_ok_and(|r| r.status().is_success()) {
                return Ok(());
            }
            if let Some(Ok(Some(status))) = self.sing_box.as_mut().map(Child::try_wait) {
                ctx.log(&format!("sing-box: {status}"));
                break;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        Err(Fail::say("Туннель не открылся. Попробуйте ещё раз", "The tunnel did not open. Try again"))
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        if let Some(child) = &mut self.sing_box {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = client()
            .post(format!("{SERVER}/{}/complete", self.session))
            .json(&json!({"success": self.success}))
            .send();
    }
}

/// sing-box config from the server's VLESS links (plain or base64); it picks the live server itself.
fn config(links: &str, port: u16) -> Option<Value> {
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(links.trim())
        .ok()
        .and_then(|b| String::from_utf8(b).ok());
    let mut outbounds: Vec<Value> = decoded.as_deref().unwrap_or(links).lines().filter_map(outbound).collect();
    let tags: Vec<String> = (0..outbounds.len()).map(|i| format!("server-{i}")).collect();
    if tags.is_empty() {
        return None;
    }
    for (o, tag) in outbounds.iter_mut().zip(&tags) {
        o["tag"] = json!(tag);
    }
    // Some networks let a server through and then freeze it. Check often, so that we leave a frozen
    // one within seconds; the big tolerance keeps us on a working one instead of chasing milliseconds.
    outbounds.push(json!({
        "type": "urltest", "tag": "best", "outbounds": tags, "url": "https://www.gstatic.com/generate_204",
        "interval": "10s", "tolerance": 10000,
    }));
    Some(json!({
        "log": {"level": "warn", "timestamp": false},
        "inbounds": [{"type": "mixed", "listen": "127.0.0.1", "listen_port": port}],
        "outbounds": outbounds,
        "route": {"final": "best"},
    }))
}

fn outbound(link: &str) -> Option<Value> {
    let url = Url::parse(link.trim()).ok().filter(|u| u.scheme() == "vless")?;
    let q: HashMap<_, _> = url.query_pairs().into_owned().collect();
    let get = |k: &str| q.get(k).cloned().unwrap_or_default();
    let fingerprint = q.get("fp").cloned().unwrap_or_else(|| "chrome".into());
    Some(json!({
        "type": "vless",
        "server": url.host_str()?,
        "server_port": url.port().unwrap_or(443),
        "uuid": url.username(),
        "flow": get("flow"),
        "tls": {
            "enabled": true,
            "server_name": get("sni"),
            "utls": {"enabled": true, "fingerprint": fingerprint},
            "reality": {"enabled": true, "public_key": get("pbk"), "short_id": get("sid")},
        },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_become_servers() {
        let links = "vless://id-1@one.example:8443?security=reality&flow=xtls-rprx-vision&sni=a.b&pbk=KEY&sid=ff#One\n\nhttps://not.vless/\nvless://id-2@two.example?pbk=K2#Two";
        let encoded = base64::engine::general_purpose::STANDARD.encode(links);
        for text in [links, encoded.as_str()] {
            let c = config(text, 1234).unwrap();
            assert_eq!(c["inbounds"][0]["listen_port"], 1234);
            assert_eq!(c["outbounds"].as_array().unwrap().len(), 3);
            assert_eq!(c["outbounds"][0]["server_port"], 8443);
            assert_eq!(c["outbounds"][0]["tls"]["reality"]["public_key"], "KEY");
            assert_eq!(c["outbounds"][1]["server_port"], 443);
            assert_eq!(c["outbounds"][2]["outbounds"], json!(["server-0", "server-1"]));
        }
        assert!(config("", 1).is_none());
        assert!(config("nonsense", 1).is_none());
    }
}
