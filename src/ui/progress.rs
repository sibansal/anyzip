//! Running jobs: the progress window and the engine's questions.

use std::time::Duration;

use anyzip::i18n::tr;
use anyzip::job::{CANCELLED, Job, Output, OverwriteAnswer, Prompt, Reply};
use egui::{Context, Ui};

use super::App;
use super::panel::group_digits;

pub type OnDone = Box<dyn FnOnce(&mut App, &Context, anyhow::Result<Output>)>;

pub struct Running {
    pub job: Job,
    on_done: Option<OnDone>,
    /// Short tasks show no window unless they take a while.
    quiet: bool,
    finished: bool,
    confirm_cancel: bool,
    paused_by_confirm: bool,
    password: String,
    show_password: bool,
}

impl App {
    fn repaint_handle(ctx: &Context) -> anyzip::job::Repaint {
        let ctx = ctx.clone();
        std::sync::Arc::new(move || ctx.request_repaint())
    }

    fn start_job(
        &mut self,
        ctx: &Context,
        title: String,
        password: Option<String>,
        quiet: bool,
        work: impl FnOnce(&mut anyzip::job::Worker) -> anyhow::Result<Output> + Send + 'static,
        on_done: impl FnOnce(&mut App, &Context, anyhow::Result<Output>) + 'static,
    ) {
        let job = Job::spawn(title, Self::repaint_handle(ctx), password, work);
        self.jobs.push(Running {
            job,
            on_done: Some(Box::new(on_done)),
            quiet,
            finished: false,
            confirm_cancel: false,
            paused_by_confirm: false,
            password: String::new(),
            show_password: false,
        });
    }

    pub fn run_job(
        &mut self,
        ctx: &Context,
        title: String,
        password: Option<String>,
        work: impl FnOnce(&mut anyzip::job::Worker) -> anyhow::Result<Output> + Send + 'static,
        on_done: impl FnOnce(&mut App, &Context, anyhow::Result<Output>) + 'static,
    ) {
        self.start_job(ctx, title, password, false, work, on_done);
    }

    pub fn quiet_job(
        &mut self,
        ctx: &Context,
        title: String,
        password: Option<String>,
        work: impl FnOnce(&mut anyzip::job::Worker) -> anyhow::Result<Output> + Send + 'static,
        on_done: impl FnOnce(&mut App, &Context, anyhow::Result<Output>) + 'static,
    ) {
        self.start_job(ctx, title, password, true, work, on_done);
    }

    pub fn show_jobs(&mut self, ctx: &Context) {
        // Completed jobs hand their result back first.
        let mut i = 0;
        while i < self.jobs.len() {
            let result = if self.jobs[i].finished {
                None
            } else {
                self.jobs[i].job.try_result()
            };
            let Some(mut result) = result else {
                i += 1;
                continue;
            };
            let errors = !self.jobs[i].job.lock().errors.is_empty();
            let on_done = self.jobs[i].on_done.take();
            // A visible window lists the errors itself.
            if errors && !self.jobs[i].quiet {
                self.jobs[i].finished = true;
                if result.is_err() {
                    result = Err(anyhow::anyhow!(CANCELLED));
                }
                i += 1;
            } else {
                self.jobs.remove(i);
            }
            if let Some(f) = on_done {
                f(self, ctx, result);
            }
        }

        let mut jobs = std::mem::take(&mut self.jobs);
        let mut closed = Vec::new();
        for (n, r) in jobs.iter_mut().enumerate() {
            let prompt = r.job.lock().prompt.clone();
            if let Some(prompt) = prompt {
                prompt_dialog(ctx, r, prompt, n);
                continue;
            }
            if r.quiet && r.job.elapsed() < Duration::from_millis(700) {
                ctx.request_repaint_after(Duration::from_millis(200));
                continue;
            }
            let title = {
                let s = r.job.lock();
                let pct = s.percent.map(|p| format!("{p}% ")).unwrap_or_default();
                let paused = if s.paused {
                    format!("{} ", tr("Paused"))
                } else {
                    String::new()
                };
                format!("{paused}{pct}{}", r.job.title)
            };
            egui::Window::new(title)
                .id(egui::Id::unique(("job", r.job.started)))
                .collapsible(true)
                .resizable(true)
                .default_width(520.0)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, n as f32 * 28.0])
                .show(ctx, |ui| {
                    if progress_body(ui, r) {
                        closed.push(n);
                    }
                });
            if !r.finished {
                ctx.request_repaint_after(Duration::from_millis(250));
            }
        }
        for n in closed.into_iter().rev() {
            jobs.remove(n);
        }
        // Jobs started while drawing are kept.
        jobs.append(&mut self.jobs);
        self.jobs = jobs;
    }
}

fn clock(d: Duration) -> String {
    let s = d.as_secs();
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

fn output_size(path: &std::path::Path) -> Option<u64> {
    if let Some(stem) = path.to_str().and_then(|s| s.strip_suffix(".001")) {
        return Some(
            (1..)
                .map_while(|i| std::fs::metadata(format!("{stem}.{i:03}")).ok())
                .map(|m| m.len())
                .sum(),
        );
    }
    std::fs::metadata(path).ok().map(|m| m.len())
}

/// Returns true when the window should close.
fn progress_body(ui: &mut Ui, r: &mut Running) -> bool {
    let elapsed = r.job.elapsed();
    let s = r.job.lock();
    let percent = s.percent.unwrap_or(0);
    let processed = s
        .processed
        .or_else(|| (s.total_bytes > 0).then(|| s.total_bytes * percent as u64 / 100));
    let speed = processed
        .filter(|_| elapsed.as_secs_f64() > 0.5)
        .map(|p| (p as f64 / elapsed.as_secs_f64()) as u64);
    let remaining = (percent > 0 && percent < 100 && !r.finished)
        .then(|| clock(elapsed.mul_f64((100 - percent) as f64 / percent as f64)));
    let packed = s.output_file.as_deref().and_then(output_size);
    let ratio = match (packed, processed) {
        (Some(c), Some(p)) if p > 0 => Some(format!("{}%", c * 100 / p)),
        _ => None,
    };
    let files = match (s.files_done, s.total_files) {
        (0, 0) => String::new(),
        (d, 0) => d.to_string(),
        (d, t) => format!("{d} / {t}"),
    };
    let size = |v: Option<u64>| v.filter(|v| *v > 0).map(group_digits).unwrap_or_default();
    let errors = s.errors.clone();
    let current = s.current.clone();
    let paused = s.paused;
    let background = s.background;
    let total = s.total_bytes;
    drop(s);

    egui::Grid::new("stats")
        .num_columns(4)
        .spacing([24.0, 4.0])
        .show(ui, |ui| {
            let pairs = [
                (
                    "Elapsed time:",
                    clock(elapsed),
                    "Total size:",
                    size(Some(total)),
                ),
                (
                    "Remaining time:",
                    remaining.unwrap_or_default(),
                    "Speed:",
                    speed
                        .map(|v| format!("{} KB/s", group_digits(v / 1024)))
                        .unwrap_or_default(),
                ),
                ("Files:", files, "Processed:", size(processed)),
                (
                    "Errors:",
                    errors.len().to_string(),
                    "Compressed size:",
                    size(packed),
                ),
                (
                    "",
                    String::new(),
                    "Compression ratio:",
                    ratio.unwrap_or_default(),
                ),
            ];
            for (a, av, b, bv) in pairs {
                ui.label(tr(a));
                ui.monospace(av);
                ui.label(tr(b));
                ui.monospace(bv);
                ui.end_row();
            }
        });
    ui.add(egui::Label::new(current).truncate());
    let bar = if r.finished {
        1.0
    } else {
        percent as f32 / 100.0
    };
    ui.add(
        egui::ProgressBar::new(bar)
            .show_percentage()
            .animate(!paused && !r.finished),
    );

    if !errors.is_empty() {
        ui.separator();
        egui::ScrollArea::vertical()
            .max_height(140.0)
            .show(ui, |ui| {
                for (i, e) in errors.iter().enumerate() {
                    ui.colored_label(ui.visuals().error_fg_color, format!("{}  {e}", i + 1));
                }
            });
    }

    let mut close = false;
    ui.separator();
    ui.horizontal(|ui| {
        if r.finished {
            close = ui.button(tr("Close")).clicked();
            return;
        }
        if r.confirm_cancel {
            ui.label(tr("Are you sure you want to cancel?"));
            let yes = ui.button(tr("Yes")).clicked();
            let no = ui.button(tr("No")).clicked();
            if yes {
                r.job.cancel();
            }
            if yes || no {
                r.confirm_cancel = false;
                if no && r.paused_by_confirm {
                    r.job.set_paused(false);
                }
            }
            return;
        }
        let label = if background {
            "Foreground"
        } else {
            "Background"
        };
        if ui.button(tr(label)).clicked() {
            r.job.set_background(!background);
        }
        if ui
            .button(tr(if paused { "Continue" } else { "Pause" }))
            .clicked()
        {
            r.job.set_paused(!paused);
        }
        if ui.button(tr("Cancel")).clicked() {
            r.confirm_cancel = true;
            r.paused_by_confirm = !paused;
            r.job.set_paused(true);
        }
    });
    close
}

fn prompt_dialog(ctx: &Context, r: &mut Running, prompt: Prompt, n: usize) {
    egui::Modal::new(egui::Id::unique(("prompt", n))).show(ctx, |ui| {
        ui.set_width(440.0);
        match prompt {
            Prompt::Password => {
                ui.heading(tr("Enter password"));
                ui.label(tr("Enter password:"));
                let edit = ui.add(
                    egui::TextEdit::singleline(&mut r.password)
                        .password(!r.show_password)
                        .desired_width(f32::INFINITY),
                );
                let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if !enter {
                    edit.request_focus();
                }
                ui.checkbox(&mut r.show_password, tr("Show password"));
                ui.horizontal(|ui| {
                    if ui.button(tr("OK")).clicked() || enter {
                        r.job
                            .reply(Reply::Password(Some(std::mem::take(&mut r.password))));
                    }
                    if ui.button(tr("Cancel")).clicked()
                        || ui.input(|i| i.key_pressed(egui::Key::Escape))
                    {
                        r.password.clear();
                        r.job.cancel();
                    }
                });
            }
            Prompt::Overwrite { existing, new } => {
                ui.heading(tr("Confirm File Replace"));
                ui.label(tr("Destination folder already contains processed file."));
                ui.add_space(6.0);
                ui.label(tr("Would you like to replace the existing file"));
                for d in [Some(&existing), None, Some(&new)] {
                    match d {
                        Some(d) => {
                            ui.indent("file", |ui| {
                                ui.strong(&d.path);
                                ui.label(format!("{}   {}", d.size, d.modified));
                            });
                        }
                        None => {
                            ui.label(tr("with this one?"));
                        }
                    }
                }
                ui.add_space(8.0);
                use OverwriteAnswer as A;
                let mut answer = None;
                for row in [
                    [
                        ("Yes", A::Yes),
                        ("Yes to All", A::YesAll),
                        ("Auto Rename", A::AutoRename),
                    ],
                    [
                        ("No", A::No),
                        ("No to All", A::NoAll),
                        ("Cancel", A::Cancel),
                    ],
                ] {
                    ui.horizontal(|ui| {
                        for (label, a) in row {
                            if ui
                                .add_sized([136.0, 22.0], egui::Button::new(tr(label)))
                                .clicked()
                            {
                                answer = Some(a);
                            }
                        }
                    });
                }
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    answer = Some(A::Cancel);
                }
                match answer {
                    Some(A::Cancel) => r.job.cancel(),
                    Some(a) => r.job.reply(Reply::Overwrite(a)),
                    None => {}
                }
            }
        }
    });
}
