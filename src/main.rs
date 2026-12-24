mod jobs;
mod system;
mod tunnel;

use jobs::{words, Ctx, Done, Fail, Words};
use std::{
    path::{Path, PathBuf},
    process::Command,
    rc::Rc,
    sync::{Arc, Mutex},
};

slint::include_modules!();

#[derive(Clone, Default)]
struct Card {
    status: Words,
    button: Words,
    primary: bool,
    phase: Phase,
    progress: f32,
}

#[derive(Default)]
struct State {
    english: bool,
    cards: [Card; 3],
    log: Vec<Words>,
    running: Option<Arc<Ctx>>,
    password: String,
    /// The job that waits for the password.
    waiting: Option<usize>,
    /// Close the window as soon as the running job has cleaned up.
    closing: bool,
}

#[derive(Clone)]
struct App {
    state: Arc<Mutex<State>>,
    window: slint::Weak<MainWindow>,
}

fn pick(english: bool, w: &Words) -> slint::SharedString {
    if english { &w.1 } else { &w.0 }.into()
}

fn update_words() -> Words {
    words("Обновить", "Update")
}

/// Shows or hides Steam's on-screen keyboard. Without Steam running the link would start Steam instead.
fn keyboard(action: &str) {
    if Command::new("pgrep").args(["-x", "steam"]).output().is_ok_and(|o| o.status.success()) {
        let _ = Command::new("xdg-open").arg(format!("steam://{action}/keyboard")).spawn();
    }
}

fn language_file() -> PathBuf {
    Path::new(&std::env::var_os("HOME").unwrap_or_default()).join(".config/gdt/lang")
}

impl App {
    fn change(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.state.lock().unwrap());
        let app = self.clone();
        let _ = self.window.upgrade_in_event_loop(move |w| app.draw(&w));
    }

    fn draw(&self, w: &MainWindow) {
        let s = self.state.lock().unwrap();
        let cards: Vec<Job> = s
            .cards
            .iter()
            .map(|c| Job {
                status: pick(s.english, &c.status),
                button: pick(s.english, &c.button),
                primary: c.primary,
                phase: c.phase,
                progress: c.progress,
            })
            .collect();
        w.set_ru(!s.english);
        w.set_jobs(Rc::new(slint::VecModel::from(cards)).into());
        w.set_busy(s.running.is_some());
        w.set_password_known(!s.password.is_empty());
        let log: Vec<_> = s.log.iter().map(|l| pick(s.english, l)).collect();
        w.set_log(log.join("\n").into());
    }

    fn log(&self, line: Words) {
        self.change(|s| {
            s.log.push(line);
            let extra = s.log.len().saturating_sub(500);
            s.log.drain(..extra);
            // Kept for "it broke yesterday": the window forgets, the file does not.
            let text: Vec<_> = s.log.iter().map(|l| l.0.as_str()).collect();
            let _ = std::fs::write(language_file().with_file_name("last.log"), text.join("\n"));
        });
    }

    /// Looks at the system again; slow, so never on the window's thread.
    fn refresh(&self, card: usize) {
        let new = match card {
            0 => steamos_card(),
            1 => flatpak_card(),
            _ => codec_card(),
        };
        self.change(|s| {
            // The first look can be slow; a job started meanwhile knows better.
            if matches!(s.cards[card].phase, Phase::Idle | Phase::Attention) {
                s.cards[card] = new;
            }
        });
    }

    fn click(&self, job: usize) {
        let mut s = self.state.lock().unwrap();
        if let Some(ctx) = s.running.clone() {
            s.cards[job].status = words("Останавливаем", "Stopping");
            drop(s);
            std::thread::spawn(move || ctx.cancel());
            return self.change(|_| ());
        }
        if s.cards[job].phase == Phase::Done && s.cards[job].primary {
            drop(s);
            if !Command::new("systemctl").arg("reboot").status().is_ok_and(|r| r.success()) {
                self.log(words("Не удалось перезагрузить, сделайте это через меню", "Could not restart, use the system menu"));
            }
            return;
        }
        // Only the SteamOS update service asks for the password.
        if job == 0 && s.password.is_empty() {
            s.waiting = Some(job);
            drop(s);
            return self.ask_password();
        }
        let (on_step, on_log) = (self.clone(), self.clone());
        let ctx = Arc::new(Ctx {
            on_step: Box::new(move |status, progress| {
                on_step.change(|s| {
                    if s.running.as_ref().is_some_and(|c| !c.cancelled.load(std::sync::atomic::Ordering::SeqCst)) {
                        s.cards[job].status = status;
                        s.cards[job].progress = progress;
                    }
                })
            }),
            on_log: Box::new(move |line| on_log.log(line)),
            cancelled: false.into(),
            child: Mutex::new(None),
        });
        s.running = Some(ctx.clone());
        s.log.clear();
        s.cards[job] = Card { button: words("Остановить", "Stop"), phase: Phase::Running, progress: -1., ..Card::default() };
        let password = s.password.clone();
        drop(s);

        let app = self.clone();
        std::thread::spawn(move || {
            let result = jobs::run(job, &ctx, &password);
            app.finish(job, result);
        });
    }

    fn finish(&self, job: usize, result: Result<Done, Fail>) {
        let card = match result {
            Ok(Done::Finished(status)) => {
                let button = if job == 2 { words("Переустановить", "Reinstall") } else { update_words() };
                Some(Card { status, button, phase: Phase::Done, ..Card::default() })
            }
            Ok(Done::NeedsReboot(status)) => Some(reboot_card(status)),
            Err(Fail::Because(status)) => {
                Some(Card { status, button: words("Повторить", "Try again"), primary: true, phase: Phase::Failed, ..Card::default() })
            }
            Err(Fail::Cancelled) => None,
        };
        self.change(|s| {
            s.running = None;
            if s.closing {
                let _ = slint::quit_event_loop();
            }
            s.cards[job] = card.clone().unwrap_or(Card { status: words("Остановлено", "Stopped"), button: update_words(), ..Card::default() });
        });
        if card.is_none() {
            self.refresh(job);
        }
    }

    fn ask_password(&self) {
        let mode = if system::has_password() { "enter" } else { "create" };
        let _ = self.window.upgrade_in_event_loop(move |w| {
            w.set_password_error("".into());
            w.set_password_mode(mode.into());
            keyboard("open");
        });
    }

    fn password_given(&self, first: String, second: String, create: bool) {
        let error = if create && first != second {
            Some(words("Пароли не совпадают", "The passwords do not match"))
        } else if create && !system::create_password(&first) {
            Some(words("Система не приняла пароль. Попробуйте длиннее", "The system rejected the password. Try a longer one"))
        } else if !system::check_password(&first) {
            Some(words(
                "Пароль не подошёл. После нескольких ошибок система делает паузу на 10 минут",
                "Wrong password. After several mistakes the system pauses for 10 minutes",
            ))
        } else {
            None
        };
        let mut waiting = None;
        if error.is_none() {
            self.change(|s| {
                s.password = first;
                waiting = s.waiting.take();
            });
        }
        let english = self.state.lock().unwrap().english;
        let _ = self.window.upgrade_in_event_loop(move |w| {
            w.set_password_checking(false);
            match error {
                Some(e) => w.set_password_error(pick(english, &e)),
                None => {
                    w.set_password_mode("".into());
                    keyboard("close");
                }
            }
        });
        if let Some(job) = waiting {
            self.click(job);
        }
    }
}

fn reboot_card(status: Words) -> Card {
    Card { status, button: words("Перезагрузить", "Restart"), primary: true, phase: Phase::Done, progress: 0. }
}

fn steamos_card() -> Card {
    let text = |name| system::atomupd(name).and_then(|v| v.as_str().map(str::to_owned));
    let Some(now) = text("CurrentVersion") else {
        return Card {
            status: words("Служба обновлений SteamOS не отвечает", "The SteamOS update service does not answer"),
            button: update_words(),
            phase: Phase::Failed,
            ..Card::default()
        };
    };
    if system::atomupd("UpdateStatus").and_then(|v| v.as_u64()) == Some(system::UPDATE_SUCCESSFUL) {
        return reboot_card(words("Обновление установлено, осталось перезагрузить", "The update is installed, restart to finish"));
    }
    let mut card = Card { button: update_words(), ..Card::default() };
    let branch = text("Branch").unwrap_or_default();
    if system::update_proxy().is_some_and(|p| system::is_stale(&p)) {
        card.status = words(
            "Прошлый запуск прервался, из-за него система не обновляется. Нажмите «Обновить»",
            "The last run was cut short and blocks system updates. Press Update",
        );
        (card.primary, card.phase) = (true, Phase::Attention);
    } else if let Some(new) = system::available_version() {
        card.status = words(format!("Есть {new}, у вас {now}, ветка {branch}"), format!("{new} is available, you have {now}, {branch} branch"));
        (card.primary, card.phase) = (true, Phase::Attention);
    } else {
        card.status = words(format!("Установлена {now}, ветка {branch}"), format!("{now} installed, {branch} branch"));
    }
    card
}

fn flatpak_card() -> Card {
    let (status, attention) = match jobs::flatpak_updates() {
        Some(0) => (words("Обновлений нет", "No updates"), false),
        Some(n) => (words(format!("Есть обновления: {n}"), format!("Updates available: {n}")), true),
        None => (words("Flathub не отвечает, обновим через туннель", "Flathub does not answer, the tunnel will help"), true),
    };
    let phase = if attention { Phase::Attention } else { Phase::Idle };
    Card { status, button: update_words(), primary: attention, phase, progress: 0. }
}

fn codec_card() -> Card {
    if system::codec_installed(Path::new(jobs::SYSTEM_FLATPAK)) {
        Card { status: words("Установлен", "Installed"), button: words("Переустановить", "Reinstall"), ..Card::default() }
    } else {
        Card { status: words("Не установлен", "Not installed"), button: words("Установить", "Install"), primary: true, phase: Phase::Attention, progress: 0. }
    }
}

/// A newer release than this one, if GitHub has it.
fn newer_release() -> Option<String> {
    let reply: serde_json::Value = reqwest::blocking::Client::builder()
        .user_agent("gdt")
        .build()
        .ok()?
        .get("https://api.github.com/repos/Nospire/GDT/releases/latest")
        .send()
        .ok()?
        .json()
        .ok()?;
    let latest = reply["tag_name"].as_str()?.trim_start_matches('v').to_owned();
    (numbers(&latest) > numbers(env!("CARGO_PKG_VERSION"))).then_some(latest)
}

fn numbers(version: &str) -> Vec<u32> {
    version.split('.').map(|n| n.parse().unwrap_or(0)).collect()
}

fn main() -> Result<(), slint::PlatformError> {
    let _ = std::fs::create_dir_all(language_file().parent().expect("has a parent"));
    system::fix_window_scale();
    let w = MainWindow::new()?;
    // Ties the window to gdt.desktop, or the taskbar shows a blank icon.
    slint::set_xdg_app_id("gdt")?;
    let checking = Card { status: words("Проверяем", "Checking"), button: update_words(), ..Card::default() };
    let state = State {
        english: std::fs::read_to_string(language_file()).is_ok_and(|l| l.trim() == "en"),
        cards: [checking.clone(), checking.clone(), checking],
        ..State::default()
    };
    let app = App { state: Arc::new(Mutex::new(state)), window: w.as_weak() };
    w.set_version(env!("CARGO_PKG_VERSION").into());
    app.draw(&w);

    for card in 0..3 {
        let app = app.clone();
        std::thread::spawn(move || app.refresh(card));
    }
    let window = w.as_weak();
    std::thread::spawn(move || {
        if let Some(v) = newer_release() {
            let _ = window.upgrade_in_event_loop(move |w| w.set_update(v.into()));
        }
    });

    let a = app.clone();
    w.on_job_clicked(move |i| a.click(i as usize));
    let a = app.clone();
    w.on_password_wanted(move || {
        a.state.lock().unwrap().waiting = None;
        a.ask_password();
    });
    let a = app.clone();
    w.on_password_given(move |first, second, create| {
        let a = a.clone();
        std::thread::spawn(move || a.password_given(first.into(), second.into(), create));
    });
    let a = app.clone();
    w.on_language_chosen(move |ru| {
        a.change(|s| s.english = !ru);
        let _ = std::fs::write(language_file(), if ru { "ru" } else { "en" });
    });
    w.on_keyboard(|action| keyboard(&action));
    w.on_open_link(|url| {
        let _ = Command::new("xdg-open").arg(url.as_str()).spawn();
    });
    w.on_update_self(|| {
        let script = "curl -fsSL https://gdt.geekcom.org/gdt | bash || read -r";
        if Command::new("konsole").args(["-e", "bash", "-c", script]).spawn().is_ok() {
            let _ = slint::quit_event_loop();
        }
    });
    let a = app.clone();
    let window = w.as_weak();
    w.window().on_close_requested(move || {
        if a.state.lock().unwrap().running.is_none() {
            return slint::CloseRequestResponse::HideWindow;
        }
        window.unwrap().set_close_asked(true);
        slint::CloseRequestResponse::KeepWindowShown
    });
    let a = app.clone();
    w.on_stop_and_close(move || {
        let mut s = a.state.lock().unwrap();
        s.closing = true;
        match s.running.clone() {
            Some(ctx) => drop(std::thread::spawn(move || ctx.cancel())),
            None => drop(slint::quit_event_loop()),
        }
    });
    w.run()
}

#[cfg(test)]
mod tests {
    #[test]
    fn versions_compare_as_numbers() {
        assert!(super::numbers("2.0.10") > super::numbers("2.0.9"));
        assert!(super::numbers("1.0.5") < super::numbers("2.0.0"));
    }
}
