//! The benchmark window.

use std::sync::Arc;

use anyzip::i18n::tr;
use anyzip::job::{Job, Prompt, Reply};
use anyzip::ops::{self, BenchReport, BenchRow};
use egui::Context;

use super::App;
use super::dialogs::{Dialog, modal};
use super::panel::group_digits;

pub struct BenchDialog {
    dict_log: u32,
    threads: u32,
    passes: u32,
    cpus: u32,
    job: Option<Job>,
    report: BenchReport,
    log: String,
    elapsed: u64,
    started: bool,
}

impl BenchDialog {
    pub fn new() -> Self {
        let cpus = std::thread::available_parallelism()
            .map(|n| n.get() as u32)
            .unwrap_or(4);
        BenchDialog {
            dict_log: 25,
            threads: cpus,
            passes: 1,
            cpus,
            job: None,
            report: BenchReport::default(),
            log: String::new(),
            elapsed: 0,
            started: false,
        }
    }

    fn stop(&mut self) {
        if let Some(j) = self.job.take() {
            j.cancel();
        }
    }

    fn start(&mut self, ctx: &Context) {
        self.stop();
        self.report = BenchReport::default();
        self.log.clear();
        let (d, t, p) = (self.dict_log, self.threads, self.passes);
        let ctx = ctx.clone();
        self.job = Some(Job::spawn(
            "Benchmark",
            Arc::new(move || ctx.request_repaint()),
            None,
            move |w| ops::benchmark(w, d, t, p),
        ));
    }

    fn poll(&mut self) {
        let Some(job) = &self.job else { return };
        self.elapsed = job.elapsed().as_secs();
        if matches!(job.lock().prompt, Some(Prompt::Password)) {
            job.reply(Reply::Password(None));
        }
        let so_far = job.lock().output.clone();
        if so_far.len() != self.log.len() {
            self.report = ops::parse_bench(&so_far);
            self.log = so_far;
        }
        if let Some(result) = job.try_result() {
            match result {
                Ok(out) => {
                    self.report = ops::parse_bench(&out.text);
                    self.log = out.text;
                }
                Err(e) => self.log = e.to_string(),
            }
            self.job = None;
        }
    }
}

impl Drop for BenchDialog {
    fn drop(&mut self) {
        self.stop();
    }
}

fn numbers(ui: &mut egui::Ui, label: &str, row: [u64; 4]) {
    ui.label(tr(label));
    let [speed, usage, rpu, rating] = row;
    for v in [
        format!("{usage}%"),
        format!("{} KB/s", group_digits(speed)),
        format!("{:.3} GIPS", rpu as f64 / 1000.0),
        format!("{:.3} GIPS", rating as f64 / 1000.0),
    ] {
        ui.monospace(v);
    }
    ui.end_row();
}

impl Dialog for BenchDialog {
    fn show(&mut self, _app: &mut App, ctx: &Context) -> bool {
        if !self.started {
            self.started = true;
            self.start(ctx);
        }
        self.poll();
        if self.job.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
        let mut restart = false;
        let mut stop = false;
        let keep = modal(ctx, &tr("Benchmark"), 600.0, |ui| {
            ui.horizontal(|ui| {
                ui.label(tr("Dictionary size:"));
                let before = (self.dict_log, self.threads, self.passes);
                egui::ComboBox::from_id_salt("bd")
                    .selected_text(anyzip::compress::size_label(1 << self.dict_log))
                    .show_ui(ui, |ui| {
                        for d in 18..=30 {
                            let label = anyzip::compress::size_label(1 << d);
                            ui.selectable_value(&mut self.dict_log, d, label);
                        }
                    });
                ui.label(tr("Number of CPU threads:"));
                egui::ComboBox::from_id_salt("bt")
                    .width(60.0)
                    .selected_text(self.threads.to_string())
                    .show_ui(ui, |ui| {
                        for t in 1..=self.cpus * 2 {
                            ui.selectable_value(&mut self.threads, t, t.to_string());
                        }
                    });
                ui.weak(format!("/ {}", self.cpus));
                ui.label(tr("Passes:"));
                egui::ComboBox::from_id_salt("bp")
                    .width(60.0)
                    .selected_text(self.passes.to_string())
                    .show_ui(ui, |ui| {
                        for p in [1, 2, 5, 10, 20, 50] {
                            ui.selectable_value(&mut self.passes, p, p.to_string());
                        }
                    });
                restart = before != (self.dict_log, self.threads, self.passes);
            });
            // Memory for the LZMA benchmark: about 11.5 x dictionary per thread pair.
            let memory = (1u64 << self.dict_log) * 23 / 2 * (self.threads.max(2) / 2) as u64;
            ui.label(format!("{}  {} MB", tr("Memory usage:"), memory >> 20));

            egui::Grid::new("bench")
                .num_columns(5)
                .spacing([20.0, 4.0])
                .show(ui, |ui| {
                    for h in ["", "CPU Usage", "Speed", "Rating / Usage", "Rating"] {
                        ui.strong(tr(h));
                    }
                    ui.end_row();
                    let current: Option<BenchRow> = self.report.rows.last().map(|r| r.1);
                    for (title, pick) in [("Compressing", 0), ("Decompressing", 1)] {
                        ui.strong(tr(title));
                        ui.end_row();
                        let get = |r: BenchRow| if pick == 0 { r.compress } else { r.decompress };
                        numbers(ui, "Current", current.map(get).unwrap_or_default());
                        numbers(
                            ui,
                            "Resulting",
                            self.report.average.map(get).unwrap_or_default(),
                        );
                    }
                    if let Some([usage, rpu, rating]) = self.report.total {
                        ui.strong(tr("Total Rating"));
                        ui.monospace(format!("{usage}%"));
                        ui.label("");
                        ui.monospace(format!("{:.3} GIPS", rpu as f64 / 1000.0));
                        ui.monospace(format!("{:.3} GIPS", rating as f64 / 1000.0));
                        ui.end_row();
                    }
                });
            ui.label(format!("{}  {} s", tr("Elapsed time:"), self.elapsed));
            if self.job.is_some() {
                ui.spinner();
            }
            ui.collapsing(tr("Log"), |ui| {
                egui::ScrollArea::vertical()
                    .max_height(180.0)
                    .show(ui, |ui| {
                        ui.monospace(&self.log);
                    });
            });
            ui.separator();
            ui.horizontal(|ui| {
                restart |= ui.button(tr("Restart")).clicked();
                stop = ui
                    .add_enabled(self.job.is_some(), egui::Button::new(tr("Stop")))
                    .clicked();
                !ui.button(tr("Cancel")).clicked()
            })
            .inner
        });
        if restart {
            self.start(ctx);
        }
        if stop {
            self.stop();
        }
        keep
    }
}
