//! Snapshots of every state of the window, as PPM: `xvfb-run cargo run --example mockup -- DIR`.
slint::include_modules!();
use std::{io::Write, rc::Rc, time::Duration};

fn job(status: &str, button: &str, phase: Phase, progress: f32) -> Job {
    let primary = matches!(phase, Phase::Attention | Phase::Failed) || button == "Перезагрузить";
    Job { status: status.into(), button: button.into(), primary, phase, progress }
}

fn main() {
    let dir = std::env::args().nth(1).expect("output directory");
    let w = MainWindow::new().unwrap();
    w.set_version("2.0.0".into());
    let steamos = job("Установлена 3.9.8, ветка stable", "Обновить", Phase::Idle, 0.);
    let flatpak = job("Есть обновления: 1", "Обновить", Phase::Attention, 0.);
    let codec = job("Установлен", "Переустановить", Phase::Idle, 0.);
    let set = |w: &MainWindow, jobs: Vec<Job>| w.set_jobs(Rc::new(slint::VecModel::from(jobs)).into());
    set(&w, vec![steamos.clone(), flatpak.clone(), codec.clone()]);

    let weak = w.as_weak();
    let step = std::cell::Cell::new(0);
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, Duration::from_millis(500), move || {
        let w = weak.unwrap();
        let n = step.get();
        let shot = w.window().take_snapshot().unwrap();
        let mut f = std::fs::File::create(format!("{dir}/{n}.ppm")).unwrap();
        writeln!(f, "P6 {} {} 255", shot.width(), shot.height()).unwrap();
        f.write_all(&shot.as_slice().iter().flat_map(|p| [p.r, p.g, p.b]).collect::<Vec<_>>()).unwrap();
        match n {
            0 => w.set_password_mode("enter".into()),
            1 => w.set_password_mode("create".into()),
            2 => {
                w.set_password_mode("".into());
                w.set_password_known(true);
                w.set_busy(true);
                w.set_details(true);
                w.set_log("Туннель открыт\nПроверяем обновления\nНайдена версия 3.9.9\nСкачиваем: 42%".into());
                set(&w, vec![job("Скачиваем 3.9.9: 42%", "Остановить", Phase::Running, 0.42), flatpak.clone(), codec.clone()]);
            }
            3 => {
                w.set_busy(false);
                w.set_details(false);
                set(&w, vec![
                    job("Версия 3.9.9 установлена, осталось перезагрузить", "Перезагрузить", Phase::Done, 1.),
                    job("Нет связи с сервером Geekcom. Проверьте интернет", "Повторить", Phase::Failed, 0.),
                    codec.clone(),
                ]);
            }
            _ => slint::quit_event_loop().unwrap(),
        }
        step.set(n + 1);
    });
    w.run().unwrap();
}
