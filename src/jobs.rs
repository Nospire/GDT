//! The three jobs behind the three buttons.
use crate::{
    system::{self, CODEC, CODEC_BRANCH},
    tunnel::Tunnel,
};
use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

/// The same words in Russian and English.
#[derive(Clone, Default)]
pub struct Words(pub String, pub String);

pub fn words(ru: impl Into<String>, en: impl Into<String>) -> Words {
    Words(ru.into(), en.into())
}

pub enum Fail {
    Cancelled,
    Because(Words),
}

impl Fail {
    pub fn say(ru: &str, en: &str) -> Fail {
        Fail::Because(words(ru, en))
    }
    pub fn internal(ctx: &Ctx, e: impl std::fmt::Display) -> Fail {
        ctx.log(&e.to_string());
        Fail::say("Что-то сломалось. Причина в «Подробностях»", "Something broke. See Details")
    }
}

/// What a running job can do to the window, and how the window stops the job.
pub struct Ctx {
    pub on_step: Box<dyn Fn(Words, f32) + Send + Sync>,
    pub on_log: Box<dyn Fn(Words) + Send + Sync>,
    pub cancelled: AtomicBool,
    pub child: Mutex<Option<u32>>,
}

impl Ctx {
    pub fn log(&self, line: &str) {
        (self.on_log)(words(line, line));
    }
    pub fn say(&self, ru: &str, en: &str) {
        (self.on_log)(words(ru, en));
    }
    fn step(&self, ru: impl Into<String>, en: impl Into<String>, progress: f32) {
        (self.on_step)(words(ru, en), progress);
    }
    pub fn check_cancelled(&self) -> Result<(), Fail> {
        if self.cancelled.load(Ordering::SeqCst) { Err(Fail::Cancelled) } else { Ok(()) }
    }
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        if let Some(pid) = *self.child.lock().unwrap() {
            let _ = Command::new("kill").arg(pid.to_string()).status();
        }
    }

    /// Runs a command through the tunnel, its output going to the log. True when it succeeded.
    fn run(&self, tunnel: &Tunnel, args: &[&str]) -> Result<bool, Fail> {
        self.log(&format!("$ {}", args.join(" ")));
        let mut command = Command::new("sh");
        command.args(["-c", "exec \"$@\" 2>&1", "sh"]).args(args).stdin(Stdio::null()).stdout(Stdio::piped());
        for name in ["http_proxy", "https_proxy", "HTTP_PROXY", "HTTPS_PROXY"] {
            command.env(name, tunnel.url());
        }
        let mut child = {
            // Under the lock, so that "Stop" sees either the flag or the process.
            let mut slot = self.child.lock().unwrap();
            self.check_cancelled()?;
            let child = command.spawn().map_err(|e| Fail::internal(self, e))?;
            *slot = Some(child.id());
            child
        };
        let mut output = BufReader::new(child.stdout.take().expect("piped"));
        let mut line = Vec::new();
        while output.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
            // A progress line redraws itself with \r: only its last state matters.
            let text = String::from_utf8_lossy(&line);
            if let Some(last) = text.trim_end().rsplit('\r').next().filter(|l| !l.is_empty()) {
                self.log(last);
            }
            line.clear();
        }
        // Forget the process before reaping it: its number may then belong to another one.
        *self.child.lock().unwrap() = None;
        let status = child.wait().map_err(|e| Fail::internal(self, e))?;
        self.check_cancelled()?;
        Ok(status.success())
    }
}

pub enum Done {
    Finished(Words),
    NeedsReboot(Words),
}

pub const ACTIONS: [&str; 3] = ["steamos-update", "flatpak-update", "openh264-fix"];

pub fn run(job: usize, ctx: &Arc<Ctx>, password: &str) -> Result<Done, Fail> {
    ctx.step("Открываем туннель", "Opening the tunnel", -1.);
    let mut tunnel = Tunnel::open(ctx, ACTIONS[job])?;
    let done = match job {
        0 => steamos(ctx, &tunnel, password),
        1 => flatpak(ctx, &tunnel),
        _ => codec(ctx, &tunnel),
    }?;
    tunnel.success = true;
    Ok(done)
}

/// Keeps the update service on our proxy while it lives.
struct ProxyGuard(Child);

impl ProxyGuard {
    fn set(ctx: &Ctx, port: u16, password: &str) -> Result<ProxyGuard, Fail> {
        let before = system::update_proxy().filter(|p| !system::is_stale(p));
        let mut child = Command::new("sudo")
            .args(["-S", "-k", "-p", "", "sh", "-c", &system::proxy_guard(port, before)])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| Fail::internal(ctx, e))?;
        let sent = child.stdin.as_mut().expect("piped").write_all(format!("{password}\n").as_bytes());
        let mut answer = String::new();
        let read = BufReader::new(child.stdout.take().expect("piped")).read_line(&mut answer);
        let guard = ProxyGuard(child);
        if sent.is_err() || read.is_err() || answer.trim() != "ready" {
            return Err(Fail::say("Не удалось направить обновление в туннель", "Could not route the update through the tunnel"));
        }
        Ok(guard)
    }
}

impl Drop for ProxyGuard {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let _ = self.0.wait();
    }
}

fn steamos(ctx: &Ctx, tunnel: &Tunnel, password: &str) -> Result<Done, Fail> {
    let _guard = ProxyGuard::set(ctx, tunnel.port, password)?;
    ctx.step("Проверяем обновления", "Checking for updates", -1.);
    if !ctx.run(tunnel, &["atomupd-manager", "check"])? {
        return Err(Fail::say("Не удалось проверить обновления", "Could not check for updates"));
    }
    let Some(version) = system::available_version() else {
        return Ok(Done::Finished(words("Обновлений нет, у вас последняя версия", "No updates, you have the latest version")));
    };
    let updated = std::thread::scope(|scope| {
        let (stop, stopped) = std::sync::mpsc::channel::<()>();
        let version = &version;
        scope.spawn(move || {
            while stopped.recv_timeout(Duration::from_secs(1)) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
                if ctx.cancelled.load(Ordering::SeqCst) {
                    system::atomupd_cancel();
                }
                let percent = system::atomupd("ProgressPercentage").and_then(|p| p.as_f64()).unwrap_or(0.);
                if percent > 0. {
                    ctx.step(format!("Ставим {version}: {percent:.0}%"), format!("Installing {version}: {percent:.0}%"), percent as f32 / 100.);
                } else {
                    ctx.step(format!("Готовим обновление до {version}"), format!("Preparing the update to {version}"), -1.);
                }
            }
        });
        // One dropped connection fails the whole update, so give it a few chances.
        let mut result = ctx.run(tunnel, &["atomupd-manager", "update"]);
        for _ in 0..2 {
            if !matches!(result, Ok(false)) {
                break;
            }
            ctx.say("Не получилось, пробуем ещё раз", "That failed, trying again");
            result = ctx.run(tunnel, &["atomupd-manager", "update"]);
        }
        drop(stop);
        result
    });
    if matches!(updated, Err(Fail::Cancelled)) {
        // Killing atomupd-manager does not stop the service behind it.
        system::atomupd_cancel();
    }
    if updated? {
        return Ok(Done::NeedsReboot(words(
            format!("Версия {version} установлена, осталось перезагрузить"),
            format!("Version {version} is installed, restart to finish"),
        )));
    }
    if let Some(why) = system::atomupd("FailureMessage").and_then(|m| m.as_str().map(str::to_owned)) {
        ctx.log(&why);
    }
    Err(Fail::say("SteamOS не обновилась. Причина в «Подробностях»", "SteamOS was not updated. See Details"))
}

fn flatpak(ctx: &Ctx, tunnel: &Tunnel) -> Result<Done, Fail> {
    ctx.step("Обновляем приложения", "Updating apps", -1.);
    let mut good = true;
    for scope in ["--system", "--user"] {
        good &= ctx.run(tunnel, &["flatpak", "update", "-y", "--noninteractive", scope])?;
    }
    if good {
        Ok(Done::Finished(words("Все приложения обновлены", "All apps are up to date")))
    } else {
        Err(Fail::say("Обновилось не всё. Причина в «Подробностях»", "Some apps were not updated. See Details"))
    }
}

fn codec(ctx: &Ctx, tunnel: &Tunnel) -> Result<Done, Fail> {
    ctx.step("Ставим кодек", "Installing the codec", -1.);
    let name = format!("{CODEC}/x86_64/{CODEC_BRANCH}");
    for scope in ["--system", "--user"] {
        // Old guides "fixed" error 403 by masking the codec; a masked one cannot be installed.
        let masked = Command::new("flatpak").args(["mask", scope]).output();
        if masked.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains(CODEC)) {
            ctx.run(tunnel, &["flatpak", "mask", scope, "--remove", CODEC])?;
        }
        ctx.run(tunnel, &["flatpak", "remote-add", scope, "--if-not-exists", "flathub", "https://dl.flathub.org/repo/flathub.flatpakrepo"])?;
        ctx.run(tunnel, &["flatpak", "install", "-y", "--noninteractive", "--reinstall", scope, "flathub", &name])?;
    }
    if !system::codec_installed(Path::new(SYSTEM_FLATPAK)) {
        return Err(Fail::say("Кодек не установился. Причина в «Подробностях»", "The codec was not installed. See Details"));
    }
    if !system::codec_installed(&user_flatpak()) {
        ctx.say("Для приложений пользователя кодек не встал, системный на месте", "The codec is installed system-wide but not for user apps");
    }
    Ok(Done::Finished(words("Кодек установлен", "The codec is installed")))
}

pub const SYSTEM_FLATPAK: &str = "/var/lib/flatpak";

pub fn user_flatpak() -> PathBuf {
    Path::new(&std::env::var_os("HOME").unwrap_or_default()).join(".local/share/flatpak")
}

/// How many Flatpak updates wait; None when Flathub cannot be asked.
pub fn flatpak_updates() -> Option<usize> {
    let mut count = 0;
    for scope in ["--system", "--user"] {
        let out = Command::new("flatpak").args(["remote-ls", "--updates", scope, "--columns=application"]).output().ok()?;
        if !out.status.success() {
            return None;
        }
        count += String::from_utf8_lossy(&out.stdout).lines().filter(|l| l.contains('.')).count();
    }
    Some(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn quiet() -> Arc<Ctx> {
        Arc::new(Ctx {
            on_step: Box::new(|_, _| ()),
            on_log: Box::new(|l| println!("{}", l.1)),
            cancelled: false.into(),
            child: Mutex::new(None),
        })
    }

    /// Talks to the real server and needs sing-box next to the test binary: `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn live_tunnel_carries_traffic_and_stops() {
        let ctx = quiet();
        let Ok(mut tunnel) = Tunnel::open(&ctx, "flatpak-update") else { panic!("no tunnel") };
        assert!(ctx.run(&tunnel, &["curl", "-fsS", "-m", "20", "-o", "/dev/null", "https://dl.flathub.org/repo/flathub.flatpakrepo"]).ok().unwrap());
        assert!(!ctx.run(&tunnel, &["false"]).ok().unwrap());

        let stopper = ctx.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(500));
            stopper.cancel();
        });
        let start = Instant::now();
        assert!(matches!(ctx.run(&tunnel, &["sleep", "30"]), Err(Fail::Cancelled)));
        assert!(start.elapsed() < Duration::from_secs(5));
        tunnel.success = true;
        let port = tunnel.port;
        drop(tunnel);
        assert!(system::is_stale(&("127.0.0.1".into(), port)));
    }
}
