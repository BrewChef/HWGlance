use crate::lang::{self, dec, tr, trf};
use crate::{collect, elevate, model::*, report, update};
use eframe::egui::{self, Color32, RichText};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

const ACCENT: Color32 = Color32::from_rgb(64, 190, 172);
const WARM: Color32 = Color32::from_rgb(240, 170, 70);
const HOT: Color32 = Color32::from_rgb(240, 95, 85);

enum Message {
    Hardware(Vec<Section>),
    NewRelease(update::Release),
    Pulse { sensors: Vec<Reading>, uptime: Option<String>, own: Option<(u64, f64)>, hints: Vec<Hint>, usage: UsageSnapshot, disks_need_admin: bool },
}

#[derive(Clone, Copy, PartialEq)]
enum Page { Overview, Usage, Sensors, Section(usize), Device(usize, usize) }

/// Seconds of history behind each small graph.
const HISTORY: usize = 60;

struct Row {
    a: Reading, min: f64, max: f64, sum: f64, n: u32, fresh: bool,
    /// (group, reading) in the order they were read.
    place: (usize, usize),
    /// Lowest, highest and number of readings since the start; "Reset min/max" leaves these alone.
    range: (f64, f64),
    seen: u32,
}

impl Row {
    /// An extra input on the motherboard's chip that is hot, but has not moved since the start.
    /// Board makers leave some of these without a probe, and then they show a made-up number.
    /// A real probe that is hot moves by a degree or two, and is then warned about as usual.
    fn doubtful(&self) -> bool {
        self.a.name.starts_with("AUXTIN") && self.a.unit == "°C"
            && heat(&self.a, self.a.value) != Heat::Normal && self.range.1 - self.range.0 < 2.0
    }

    /// Half a minute without movement is enough to say so.
    fn probably_not_connected(&self) -> bool {
        self.doubtful() && self.seen >= 30
    }

    fn name(&self) -> String {
        if self.probably_not_connected() { trf("{} (probably not connected)", &[&self.a.name]) } else { self.a.name.clone() }
    }

    fn color(&self, v: f64) -> Color32 {
        if self.probably_not_connected() { return Color32::from_gray(130); }
        if self.doubtful() { return Color32::from_gray(225); }
        color(&self.a, v)
    }
}

struct App {
    rx: Receiver<Message>,
    hw: Vec<Section>,
    rows: Vec<Row>,
    page: Page,
    show_private: bool,
    search: String,
    status: String,
    own: Option<(u64, f64)>,
    hints: Vec<Hint>,
    new_release: Option<update::Release>,
    /// Wakes the worker so a language change shows at once.
    wake: Sender<()>,
    usage: UsageSnapshot,
    history: HashMap<String, VecDeque<f64>>,
    /// Processes are only read while the Usage page is open.
    want_processes: Arc<AtomicBool>,
    disks_need_admin: bool,
}

pub fn start(network: bool) -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1080.0, 720.0])
            .with_min_inner_size([680.0, 420.0]).with_app_id("hwglance")
            // A Mac app brings its own icon, and an empty one here leaves it alone.
            .with_icon(if cfg!(target_os = "macos") { egui::IconData::default() }
                else { eframe::icon_data::from_png_bytes(include_bytes!("../icon.png")).expect("valid icon") }),
        ..Default::default()
    };
    eframe::run_native("HWGlance", options, Box::new(|cc| {
        cc.egui_ctx.set_theme(egui::Theme::Dark);
        cc.egui_ctx.all_styles_mut(|s| {
            for f in s.text_styles.values_mut() { f.size *= 1.15; }
            s.spacing.item_spacing = egui::vec2(8.0, 6.0);
            s.visuals.selection.bg_fill = Color32::from_rgb(28, 92, 84);
            s.visuals.override_text_color = Some(Color32::from_gray(225));
        });
        let (tx, rx) = channel();
        let (wake, woken) = channel();
        let ctx = cc.egui_ctx.clone();
        let want_processes = Arc::new(AtomicBool::new(false));
        let want = want_processes.clone();
        if network {
            let (tx, ctx) = (tx.clone(), ctx.clone());
            std::thread::spawn(move || {
                if let Some(n) = update::check() {
                    let _ = tx.send(Message::NewRelease(n));
                    ctx.request_repaint();
                }
            });
        }
        // Own thread: some sensors (and nvidia-smi) are slow and must not freeze the window.
        std::thread::spawn(move || {
            if tx.send(Message::Hardware(collect::collect())).is_err() { return; }
            ctx.request_repaint();
            let mut s = collect::Sensors::default();
            s.read();
            let mut language = lang::get();
            let mut disks_ready = false;
            let mut own = collect::SelfUsage::default();
            own.read();
            let mut usage = collect::Usage::default();
            usage.read(false);
            loop {
                let _ = woken.recv_timeout(Duration::from_secs(1));
                // The helper's first look at the disks adds to the Storage page.
                if lang::get() != language || elevate::disks_ready() != disks_ready {
                    (language, disks_ready) = (lang::get(), elevate::disks_ready());
                    if tx.send(Message::Hardware(collect::collect())).is_err() { return; }
                }
                if tx.send(Message::Pulse { sensors: s.read(), uptime: collect::uptime(), own: own.read(), hints: collect::hints(),
                    usage: usage.read(want.load(Ordering::Relaxed)), disks_need_admin: collect::disks_need_admin() }).is_err() { return; }
                ctx.request_repaint();
            }
        });
        Ok(Box::new(App { rx, hw: vec![], rows: vec![], page: Page::Overview, show_private: false,
            search: String::new(), status: String::new(), own: None, hints: vec![], new_release: None, wake,
            usage: UsageSnapshot::default(), history: HashMap::new(), want_processes, disks_need_admin: false }))
    }))
}

impl App {
    fn receive(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Message::Hardware(h) => {
                    self.hw = h;
                    // The hardware may have changed since last time (a USB device unplugged).
                    let valid = match self.page {
                        Page::Section(i) => i < self.hw.len(),
                        Page::Device(i, j) => self.hw.get(i).is_some_and(|s| j < s.devices.len()),
                        _ => true,
                    };
                    if !valid { self.page = Page::Overview; }
                }
                Message::NewRelease(n) => self.new_release = Some(n),
                Message::Pulse { sensors: v, uptime, own, hints, usage, disks_need_admin } => {
                    self.disks_need_admin = disks_need_admin;
                    self.own = own;
                    self.hints = hints;
                    self.remember(&v, &usage);
                    self.usage = usage;
                    let fields = self.hw.iter_mut().flat_map(|s| &mut s.devices).flat_map(|e| &mut e.fields);
                    if let (Some(f), Some(o)) = (fields.into_iter().find(|f| f.name == tr("Uptime")), uptime) { f.value = o; }
                    update_rows(&mut self.rows, v);
                }
            }
        }
    }

    fn save(&mut self, kind: &str) {
        let readings: Vec<Reading> = self.rows.iter().map(|r| Reading { name: r.name(), ..r.a.clone() }).collect();
        let t = if kind == "html" { report::html(&self.hw, &readings, self.show_private) }
            else { report::json(&self.hw, &readings, self.show_private) };
        let home = std::env::var("HOME").or(std::env::var("USERPROFILE")).unwrap_or(".".into());
        let file = std::path::Path::new(&home).join(format!("hwglance-report.{kind}"));
        self.status = match std::fs::write(&file, t) {
            Ok(()) => trf("Saved: {}", &[&file.display()]),
            Err(e) => trf("Could not save: {}", &[&e]),
        };
    }

    fn field_table(&self, ui: &mut egui::Ui, id: impl std::hash::Hash + std::fmt::Debug, e: &Device) {
        egui::Grid::new(id).num_columns(2).striped(true).spacing([24.0, 7.0]).min_col_width(190.0).show(ui, |ui| {
            for f in &e.fields {
                ui.label(RichText::new(&f.name).color(Color32::from_gray(160)));
                ui.horizontal_wrapped(|ui| {
                    ui.set_min_width(ui.available_width()); // full-width stripes
                    let t = RichText::new(report::show(f, self.show_private));
                    let hidden = f.private && !self.show_private;
                    ui.label(if hidden { t.weak() } else { t });
                });
                ui.end_row();
            }
        });
    }

    fn overview(&mut self, ui: &mut egui::Ui) {
        ui.heading(tr("Overview"));
        ui.add_space(8.0);
        if self.hw.is_empty() { ui.spinner(); return; }
        for h in &self.hints {
            egui::Frame::group(ui.style()).stroke(egui::Stroke::new(1.0, WARM)).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(&h.text);
                if let Some(c) = &h.command {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(c).monospace().color(WARM));
                        if ui.small_button(tr("Copy")).clicked() { ui.ctx().copy_text(c.clone()); }
                    });
                }
            });
        }
        let mut new = None;
        egui::Grid::new("overview").num_columns(2).striped(true).spacing([24.0, 12.0]).min_col_width(140.0).show(ui, |ui| {
            for (i, s) in self.hw.iter().enumerate() {
                if ui.link(RichText::new(&s.name).color(ACCENT)).clicked() { new = Some(Page::Section(i)); }
                ui.horizontal_wrapped(|ui| {
                    ui.set_min_width(ui.available_width()); // full-width stripes
                    ui.label(&s.summary);
                });
                ui.end_row();
            }
        });
        // One temperature per device: the main probe when known, otherwise the highest.
        // Motherboard chips often have inputs without a probe, which show random numbers.
        let mut t: Vec<&Row> = vec![];
        for r in self.rows.iter().filter(|r| r.a.unit == "°C" && !r.doubtful()) {
            match t.iter_mut().find(|x| x.a.group == r.a.group) {
                Some(x) => {
                    let (new, old) = (is_main_probe(&r.a.name), is_main_probe(&x.a.name));
                    if new && !old || new == old && r.a.value > x.a.value { *x = r }
                }
                None => t.push(r),
            }
        }
        t.sort_by_key(|r| ["Processor", "Graphics", "Motherboard", "Disk", "Memory module"].iter()
            .position(|p| r.a.group.starts_with(tr(p))).unwrap_or(9));
        let extras = |g: &str| {
            let value_of = |g: &str, n: &str| self.rows.iter().find(|r| r.a.group == g && r.a.name == n)
                .map(|r| r.a.format(r.a.value));
            let l = if g.starts_with(tr("Processor")) { value_of(tr("Load"), tr("Processor")) } else { value_of(g, tr("Load")) };
            let w = value_of(g, tr("Power")).or(value_of(g, &format!("{} 1", tr("Power"))));
            [l.map(|l| trf("{} load", &[&l])), w].into_iter().flatten().map(|x| format!("  ·  {x}")).collect::<String>()
        };
        ui.add_space(20.0);
        ui.label(RichText::new(tr("Temperatures now")).strong().size(17.0));
        ui.add_space(4.0);
        if t.is_empty() { ui.weak(tr("No temperature sensors found.")); }
        egui::Grid::new("temp").num_columns(2).striped(true).spacing([24.0, 8.0]).min_col_width(140.0).show(ui, |ui| {
            for r in t {
                ui.label(RichText::new(r.a.format(r.a.value)).strong().size(17.0).color(r.color(r.a.value)));
                ui.label(format!("{}{}", r.a.group, extras(&r.a.group)));
                ui.end_row();
            }
        });
        if let Some(n) = new { self.page = n; }
    }

    fn sensor_page(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading(tr("Sensors"));
            if ui.button(tr("Reset min/max")).clicked() {
                for r in &mut self.rows { r.min = r.a.value; r.max = r.a.value; r.sum = r.a.value; r.n = 1; }
            }
        });
        if let Some(note) = collect::sensor_note() { ui.weak(tr(note)); }
        ui.add_space(8.0);
        if self.rows.is_empty() { ui.spinner(); return; }
        let mut i = 0;
        while i < self.rows.len() {
            let g = self.rows[i].a.group.clone();
            let end = i + self.rows[i..].iter().take_while(|r| r.a.group == g).count();
            egui::CollapsingHeader::new(RichText::new(&g).color(ACCENT).strong()).default_open(g != tr(THREAD_LOAD) && g != tr(THREAD_FREQ)).show(ui, |ui| {
                egui::Grid::new(("sensor", &g)).num_columns(5).striped(true).spacing([20.0, 5.0]).min_col_width(95.0).show(ui, |ui| {
                    for h in ["Sensor", "Now", "Min", "Max", "Average"] { ui.weak(tr(h)); }
                    ui.end_row();
                    for r in &self.rows[i..end] {
                        ui.scope(|ui| {
                            ui.set_width(if r.probably_not_connected() { 270.0 } else { 210.0 });
                            let label = ui.add(egui::Label::new(r.name()).truncate());
                            if r.a.name.starts_with("AUXTIN") {
                                label.on_hover_text(tr("An extra input on the motherboard's monitoring chip. The board maker decides what it measures, if anything. Without a probe it shows a number that means nothing."));
                            }
                        });
                        for (nr, v) in [r.a.value, r.min, r.max, r.sum / r.n as f64].into_iter().enumerate() {
                            let t = RichText::new(r.a.format(v)).color(r.color(v));
                            ui.label(if nr == 0 { t.strong() } else { t });
                        }
                        ui.end_row();
                    }
                });
            });
            i = end;
        }
    }

    fn remember(&mut self, readings: &[Reading], u: &UsageSnapshot) {
        let mut push = |k: String, v: f64| {
            let h = self.history.entry(k).or_default();
            if h.len() >= HISTORY { h.pop_front(); }
            h.push_back(v);
        };
        for r in readings.iter().filter(|r| r.name == tr("Load") || r.group == tr("Load") && r.name == tr("Processor")) {
            push(r.group.clone(), r.value);
        }
        push("net".into(), u.nets.iter().map(|n| n.down + n.up).sum());
        push("disk".into(), u.disks.iter().map(|d| d.read + d.write).sum());
    }

    fn reading(&self, group: &str, name: &str) -> Option<&Reading> {
        self.rows.iter().map(|r| &r.a).find(|a| a.group == group && a.name == name)
    }

    fn usage_page(&self, ui: &mut egui::Ui) {
        ui.heading(tr("Usage"));
        ui.add_space(8.0);
        let u = self.usage.clone();
        let cpu_extra = self.cpu_extra();
        let gpus: Vec<String> = self.rows.iter().map(|r| r.a.group.clone())
            .filter(|g| g.starts_with(tr("Graphics")) && self.reading(g, tr("Load")).is_some())
            .fold(vec![], |mut v, g| { if !v.contains(&g) { v.push(g); } v });
        type Card<'a> = (String, String, Box<dyn FnOnce(&mut egui::Ui) + 'a>);
        let mut cards: Vec<Card> = vec![(tr("Processor").into(), cpu_extra, Box::new(move |ui| self.cpu_card(ui)))];
        for g in gpus {
            let t = self.rows.iter().filter(|r| r.a.group == g && r.a.unit == "°C").map(|r| r.a.value).reduce(f64::max);
            let w = self.reading(&g, tr("Power")).map(|r| r.format(r.value));
            let extra = [t.map(|t| format!("{} °C", fmt1(t))), w].into_iter().flatten().collect::<Vec<_>>().join(" · ");
            let title = g.strip_prefix(&format!("{}: ", tr("Graphics"))).unwrap_or(&g).to_string();
            let u = u.clone();
            cards.push((title, extra, Box::new(move |ui| self.gpu_card(ui, &g, &u))));
        }
        let (d, n) = (self.history.get("disk"), self.history.get("net"));
        let (u1, u2, u3, u4) = (u.clone(), u.clone(), u.clone(), u.clone());
        cards.push((tr("Memory").into(), gib(u.mem_total), Box::new(move |ui| memory_card(ui, &u1))));
        cards.push((tr("Disks").into(), tr("read / write").into(), Box::new(move |ui| disk_card(ui, &u2, d))));
        cards.push((tr("Network").into(), String::new(), Box::new(move |ui| net_card(ui, &u3, n))));
        cards.push((tr("Most active").into(), tr("CPU · memory").into(), Box::new(move |ui| process_card(ui, &u4))));
        // As many columns as fit; cards are dealt out left to right.
        let columns = ((ui.available_width() + 12.0) / 312.0).floor().max(1.0) as usize;
        let mut dealt: Vec<Vec<Card>> = (0..columns).map(|_| vec![]).collect();
        for (i, c) in cards.into_iter().enumerate() { dealt[i % columns].push(c); }
        ui.columns(columns, |cols| {
            for (col, cards) in cols.iter_mut().zip(dealt) {
                for (title, extra, body) in cards {
                    card(col, &title, &extra, body);
                    col.add_space(4.0);
                }
            }
        });
    }

    fn cpu_extra(&self) -> String {
        self.rows.iter().filter(|r| r.a.group.starts_with(tr("Processor")) && r.a.unit == "°C")
            .max_by_key(|r| is_main_probe(&r.a.name)).map(|r| format!("{} °C", fmt1(r.a.value))).unwrap_or_default()
    }

    fn cpu_card(&self, ui: &mut egui::Ui) {
        let total = self.reading(tr("Load"), tr("Processor")).map(|r| r.value).unwrap_or(0.0);
        big_value(ui, &format!("{} %", fmt0(total)));
        bar(ui, total / 100.0, load_color(total));
        spark(ui, self.history.get(tr("Load")), 100.0, load_color(total));
        let threads: Vec<f64> = self.rows.iter().filter(|r| r.a.group == tr(THREAD_LOAD)).map(|r| r.a.value).collect();
        if !threads.is_empty() {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 16.0), egui::Sense::hover());
            let w = rect.width() / threads.len() as f32;
            for (i, v) in threads.iter().enumerate() {
                let x = rect.left() + i as f32 * w;
                let r = egui::Rect::from_min_max(egui::pos2(x + 1.0, rect.top()), egui::pos2(x + w - 1.0, rect.bottom()));
                ui.painter().rect_filled(r, 2.0, Color32::from_gray(50));
                let h = r.height() * (*v as f32 / 100.0).clamp(0.0, 1.0);
                ui.painter().rect_filled(egui::Rect::from_min_max(egui::pos2(r.left(), r.bottom() - h), r.max), 2.0, load_color(*v));
            }
        }
        let freq: Vec<f64> = self.rows.iter().filter(|r| r.a.group == tr(THREAD_FREQ)).map(|r| r.a.value).collect();
        let mut line = trf("{} threads", &[&threads.len().max(freq.len())]);
        if !freq.is_empty() {
            line += &trf(" · {} GHz average", &[&fmt2(freq.iter().sum::<f64>() / freq.len() as f64 / 1000.0)]);
        }
        ui.weak(line);
        let access = collect::power_access();
        if access == collect::PowerAccess::Driver {
            let note = tr(collect::sensor_note().unwrap_or_default());
            row(ui, tr("Temperature"), tr("Requires driver")).on_hover_text(note);
            row(ui, tr("Power"), tr("Requires driver")).on_hover_text(note);
            ui.hyperlink_to(tr("Get the PawnIO driver"), "https://pawnio.eu");
            return;
        }
        if access == collect::PowerAccess::Open {
            for n in ["Temperature", "Power"] {
                if let Some(r) = self.reading(tr("Processor"), tr(n)) { row(ui, tr(n), &r.format(r.value)); }
            }
            return;
        }
        let state = elevate::state();
        // The helper runs, for the disks or the motherboard, but the processor's sensors are out of reach.
        if let Some(why) = elevate::cpu_missing().filter(|_| state == elevate::State::On) { ui.weak(why); return; }
        let waiting = state == elevate::State::Asking || state == elevate::State::On;
        // Linux shows the processor temperature among its ordinary sensors; Windows gets it from the helper.
        if cfg!(windows) {
            let t = elevate::cpu_temp();
            row(ui, tr("Temperature"), &match t {
                Some(t) => format!("{} °C", fmt1(t)),
                None if waiting => tr("Waiting…").to_string(),
                None => tr("Requires administrator").to_string(),
            });
        }
        ui.horizontal(|ui| {
            ui.label(tr("Power"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if let Some(w) = elevate::cpu_power() {
                    ui.label(format!("{} W", fmt1(w)));
                } else if waiting {
                    ui.weak(tr("Waiting…"));
                } else {
                    if ui.small_button(tr("Show")).on_hover_text(admin_tip()).clicked() { start_helper(ui); }
                    ui.weak(tr("Requires administrator"));
                }
            });
        });
        if let elevate::State::Failed(why) = state { ui.weak(why); }
    }

    fn gpu_card(&self, ui: &mut egui::Ui, g: &str, u: &UsageSnapshot) {
        let load = self.reading(g, tr("Load")).map(|r| r.value).unwrap_or(0.0);
        big_value(ui, &format!("{} %", fmt0(load)));
        bar(ui, load / 100.0, load_color(load));
        spark(ui, self.history.get(g), 100.0, load_color(load));
        let used = self.reading(g, tr("Graphics memory in use")).map(|r| r.value * (1u64 << 30) as f64);
        let total = u.vram_total.iter().find(|(n, _)| n == g).map(|(_, t)| *t as f64);
        if let Some(used) = used {
            row(ui, tr("Graphics memory"), &match total {
                Some(t) => format!("{} / {}", gib(used as u64), gib(t as u64)),
                None => gib(used as u64),
            });
            if let Some(t) = total {
                let share = used / t * 100.0;
                bar(ui, share / 100.0, load_color(share));
            }
        }
    }

    /// On the Storage page: SATA disks only tell administrators about their health.
    fn disk_button(&self, ui: &mut egui::Ui, section: &str) {
        if section != tr("Storage") || !self.disks_need_admin { return; }
        let state = elevate::state();
        if state == elevate::State::On { return; }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if state == elevate::State::Asking { ui.weak(tr("Waiting…")); return; }
            if ui.button(tr("Show health of all disks")).on_hover_text(admin_tip()).clicked() { start_helper(ui); }
            ui.weak(tr("Requires administrator"));
        });
        if let elevate::State::Failed(why) = state { ui.weak(why); }
    }

    fn language_menu(&mut self, ui: &mut egui::Ui) {
        let before = lang::get();
        let mut choice = before;
        egui::ComboBox::from_id_salt("language").width(80.0).selected_text(lang::ALL[before as usize].2).show_ui(ui, |ui| {
            for (l, _, name) in lang::ALL { ui.selectable_value(&mut choice, l, name); }
        });
        if choice != before {
            lang::set(choice);
            if let Err(e) = lang::save(choice) { self.status = trf("Could not save: {}", &[&e]); }
            self.rows.clear();
            let _ = self.wake.send(());
        }
    }

    fn menu(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.add(egui::TextEdit::singleline(&mut self.search).hint_text(tr("Search devices")).desired_width(f32::INFINITY));
        ui.add_space(4.0);
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.selectable_value(&mut self.page, Page::Overview, tr("Overview"));
            ui.selectable_value(&mut self.page, Page::Usage, tr("Usage"));
            ui.selectable_value(&mut self.page, Page::Sensors, tr("Sensors"));
            ui.separator();
            let search = self.search.to_lowercase();
            for (i, s) in self.hw.iter().enumerate() {
                let matches = |e: &Device| search.is_empty() || s.name.to_lowercase().contains(&search)
                    || e.name.to_lowercase().contains(&search)
                    || e.fields.iter().any(|f| !f.private && f.value.to_lowercase().contains(&search));
                if !s.devices.iter().any(matches) { continue; }
                if s.devices.len() == 1 {
                    // No arrow when there is nothing to expand. The indent keeps the names aligned.
                    ui.horizontal(|ui| {
                        ui.add_space(ui.spacing().indent);
                        ui.selectable_value(&mut self.page, Page::Section(i), &s.name);
                    });
                    continue;
                }
                let id = ui.make_persistent_id(("tree", i));
                let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false);
                if !search.is_empty() { state.set_open(true); }
                let mut name_clicked = false;
                let mut header = state.show_header(ui, |ui| {
                    name_clicked = ui.selectable_value(&mut self.page, Page::Section(i), &s.name).clicked();
                });
                // The name works like the small arrow, as the groups on the Sensors page do, and also shows its page.
                if name_clicked { header.toggle(); }
                header.body(|ui| {
                    // A device named like its section is the section's own page, not a sub-item.
                    for (j, e) in s.devices.iter().enumerate().filter(|(_, e)| e.name != s.name && matches(e)) {
                        let r = ui.add(egui::Button::selectable(self.page == Page::Device(i, j), &e.name).truncate());
                        if r.clicked() { self.page = Page::Device(i, j); }
                    }
                });
            }
        });
    }
}

/// Takes in new readings, keeping the lowest, highest and average so far. The rows follow the order
/// of the readings, with everything in one group together, however late a sensor turns up.
fn update_rows(rows: &mut Vec<Row>, readings: Vec<Reading>) {
    rows.iter_mut().for_each(|r| r.fresh = false);
    let mut groups: Vec<String> = vec![];
    for (i, a) in readings.into_iter().enumerate() {
        let group = groups.iter().position(|g| *g == a.group).unwrap_or_else(|| {
            groups.push(a.group.clone());
            groups.len() - 1
        });
        let place = (group, i);
        match rows.iter_mut().find(|r| !r.fresh && r.a.group == a.group && r.a.name == a.name && r.a.unit == a.unit) {
            Some(r) => {
                r.min = r.min.min(a.value);
                r.max = r.max.max(a.value);
                r.sum += a.value;
                r.n += 1;
                r.fresh = true;
                r.place = place;
                r.range = (r.range.0.min(a.value), r.range.1.max(a.value));
                r.seen += 1;
                r.a = a;
            }
            None => rows.push(Row { min: a.value, max: a.value, sum: a.value, n: 1, fresh: true, place, range: (a.value, a.value), seen: 1, a }),
        }
    }
    rows.retain(|r| r.fresh); // e.g. a USB disk that was unplugged
    rows.sort_by_key(|r| r.place);
}

fn admin_tip() -> &'static str {
    tr(if cfg!(windows) {
        "Asks Windows for administrator approval. Only a small helper runs with administrator rights, it only reads, and it stops when HWGlance closes."
    } else {
        "Asks for the administrator password. Only a small helper runs with administrator rights, and it stops when HWGlance closes."
    })
}

fn start_helper(ui: &egui::Ui) {
    let ctx = ui.ctx().clone();
    elevate::start(move || ctx.request_repaint());
}

fn is_main_probe(name: &str) -> bool {
    ["SYSTIN", "System", "Motherboard", "Composite", "Tctl", "Package id 0", "edge"].contains(&name)
}

#[derive(PartialEq)]
enum Heat { Normal, Warm, Hot }

fn heat(a: &Reading, v: f64) -> Heat {
    if a.unit != "°C" { return Heat::Normal; }
    let limit = a.limit.unwrap_or(95.0);
    if v >= limit - 5.0 { Heat::Hot } else if v >= limit - 20.0 { Heat::Warm } else { Heat::Normal }
}

fn color(a: &Reading, v: f64) -> Color32 {
    match heat(a, v) { Heat::Hot => HOT, Heat::Warm => WARM, Heat::Normal => Color32::from_gray(225) }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        self.receive();
        self.want_processes.store(self.page == Page::Usage, Ordering::Relaxed);
        egui::Panel::bottom("bottom").show(ui, |ui| {
            ui.add_space(3.0);
            ui.horizontal(|ui| {
                if ui.button(tr("Save HTML report")).clicked() { self.save("html"); }
                if ui.button(tr("Save JSON")).clicked() { self.save("json"); }
                ui.checkbox(&mut self.show_private, tr("Show serial numbers, keys and addresses"));
                ui.weak(&self.status);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some((_, k)) = collect::clock() { ui.label(k); }
                    ui.add_space(8.0);
                    self.language_menu(ui);
                    if let Some((m, c)) = self.own {
                        ui.add_space(12.0);
                        ui.weak(format!("HWGlance {}: {:.0} MB, {} % CPU", env!("CARGO_PKG_VERSION"), m as f64 / 1e6, format!("{c:.1}").replace('.', dec())))
                            .on_hover_text(tr("The app's own usage. CPU is a share of the whole processor."));
                    }
                    if let Some(n) = &self.new_release {
                        ui.add_space(12.0);
                        ui.hyperlink_to(RichText::new(trf("New version: {}", &[&n.version])).color(WARM), &n.page);
                    }
                });
            });
            ui.add_space(3.0);
        });
        egui::Panel::left("menu").default_size(290.0).min_size(180.0).show(ui, |ui| self.menu(ui));
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).id_salt(match self.page {
                Page::Overview => (0, 0), Page::Usage => (9, 0), Page::Sensors => (1, 0), Page::Section(i) => (2, i), Page::Device(i, j) => (3 + i, j),
            }).show(ui, |ui| match self.page {
                Page::Overview => self.overview(ui),
                Page::Usage => self.usage_page(ui),
                Page::Sensors => self.sensor_page(ui),
                Page::Section(i) => {
                    let s = &self.hw[i];
                    ui.heading(&s.name);
                    self.disk_button(ui, &s.name);
                    for (j, e) in s.devices.iter().enumerate() {
                        ui.add_space(12.0);
                        if e.name != s.name {
                            ui.label(RichText::new(&e.name).strong().size(17.0).color(ACCENT));
                        }
                        self.field_table(ui, (i, j), e);
                    }
                }
                Page::Device(i, j) => {
                    let e = &self.hw[i].devices[j];
                    ui.heading(&e.name);
                    self.disk_button(ui, &self.hw[i].name);
                    ui.add_space(8.0);
                    self.field_table(ui, (i, j), e);
                }
            });
        });
    }
}

fn fmt0(v: f64) -> String { format!("{v:.0}") }
fn fmt1(v: f64) -> String { format!("{v:.1}").replace('.', dec()) }
fn fmt2(v: f64) -> String { format!("{v:.2}").replace('.', dec()) }

/// Bytes per second, readable at a glance.
fn rate(b: f64) -> String {
    if b >= 1e9 { format!("{} GB/s", fmt1(b / 1e9)) }
    else if b >= 1e6 { format!("{} MB/s", fmt1(b / 1e6)) }
    else { format!("{} kB/s", fmt0(b / 1e3)) }
}

fn load_color(percent: f64) -> Color32 {
    if percent >= 90.0 { HOT } else if percent >= 75.0 { WARM } else { ACCENT }
}

fn card(ui: &mut egui::Ui, title: &str, extra: &str, body: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::group(ui.style()).inner_margin(12.0).corner_radius(10.0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.weak(extra);
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(title).color(ACCENT).strong()).truncate());
                });
            });
        });
        body(ui);
    });
}

fn big_value(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(26.0).strong());
}

fn bar(ui: &mut egui::Ui, fraction: f64, color: Color32) {
    ui.add(egui::ProgressBar::new(fraction.clamp(0.0, 1.0) as f32).desired_height(8.0).fill(color));
}

fn row(ui: &mut egui::Ui, left: &str, right: &str) -> egui::Response {
    ui.horizontal(|ui| {
        ui.label(left);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { ui.label(right); });
    }).response
}

/// The last minute as a small line. `max` 0 scales to the highest value in view.
fn spark(ui: &mut egui::Ui, data: Option<&VecDeque<f64>>, max: f64, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 30.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 3.0, Color32::from_gray(32));
    let Some(d) = data.filter(|d| d.len() > 1) else { return };
    let top = if max > 0.0 { max } else { d.iter().copied().fold(1.0, f64::max) };
    let step = rect.width() / (HISTORY - 1) as f32;
    let start = HISTORY - d.len();
    let points: Vec<egui::Pos2> = d.iter().enumerate().map(|(i, v)| egui::pos2(
        rect.left() + (start + i) as f32 * step,
        rect.bottom() - 2.0 - (rect.height() - 4.0) * (*v / top).clamp(0.0, 1.0) as f32)).collect();
    ui.painter().add(egui::Shape::line(points, egui::Stroke::new(1.5, color)));
}

fn memory_card(ui: &mut egui::Ui, u: &UsageSnapshot) {
    let t = u.mem_total.max(1) as f64;
    big_value(ui, &format!("{} %", fmt0(u.mem_used as f64 / t * 100.0)));
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 8.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 4.0, Color32::from_gray(50));
    let used_w = rect.width() * (u.mem_used as f64 / t) as f32;
    let cache_w = (rect.width() * (u.mem_cache as f64 / t) as f32).min(rect.width() - used_w);
    ui.painter().rect_filled(egui::Rect::from_min_size(rect.min, egui::vec2(used_w, rect.height())), 4.0, ACCENT);
    ui.painter().rect_filled(egui::Rect::from_min_size(rect.min + egui::vec2(used_w, 0.0), egui::vec2(cache_w, rect.height())), 0.0, Color32::from_rgb(28, 92, 84));
    row(ui, tr("In use"), &gib(u.mem_used));
    row(ui, tr("Cache"), &gib(u.mem_cache))
        .on_hover_text(tr("Files kept in memory to speed things up. Freed automatically when programs need the memory."));
    row(ui, tr("Free"), &gib(u.mem_free));
    if u.swap_total > 0 { row(ui, tr("Swap"), &format!("{} / {}", gib(u.swap_used), gib(u.swap_total))); }
}

fn disk_card(ui: &mut egui::Ui, u: &UsageSnapshot, history: Option<&VecDeque<f64>>) {
    for d in &u.disks { row(ui, &d.name, &format!("{} / {}", rate(d.read), rate(d.write))); }
    spark(ui, history, 0.0, ACCENT);
    for (mp, total, free) in &u.filesystems {
        let used = total.saturating_sub(*free) as f64 / (*total).max(1) as f64 * 100.0;
        row(ui, mp, &trf("{} of {} used", &[&gib(total - free), &gib(*total)]));
        bar(ui, used / 100.0, load_color(used));
    }
}

fn net_card(ui: &mut egui::Ui, u: &UsageSnapshot, history: Option<&VecDeque<f64>>) {
    for n in &u.nets {
        ui.weak(&n.name);
        row(ui, tr("Down"), &rate(n.down));
        row(ui, tr("Up"), &rate(n.up));
    }
    spark(ui, history, 0.0, ACCENT);
}

fn process_card(ui: &mut egui::Ui, u: &UsageSnapshot) {
    if u.processes.is_empty() { ui.weak(tr("Measuring…")); return; }
    for p in &u.processes {
        row(ui, &p.name, &format!("{} % · {}", fmt1(p.cpu), gib(p.memory)));
    }
}

#[cfg(test)]
mod test {
    use super::*;

    fn reading(group: &str, name: &str, value: f64) -> Reading {
        Reading { group: group.into(), name: name.into(), value, unit: "", limit: None }
    }

    /// AUXTIN0 on a B650 board without a probe: exactly 80 °C from start to end.
    #[test]
    fn an_input_without_a_probe_gives_no_warning() {
        let feed = |values: &[f64], name: &str| {
            let mut rows = vec![];
            for v in values { update_rows(&mut rows, vec![Reading { unit: "°C", ..reading("Motherboard", name, *v) }]); }
            rows.remove(0)
        };
        let still = feed(&[80.0; 40], "AUXTIN0");
        assert!(still.probably_not_connected() && still.color(80.0) != WARM);
        // Too early to say anything, but no warning either.
        let early = feed(&[80.0; 5], "AUXTIN0");
        assert!(!early.probably_not_connected() && early.color(80.0) != WARM);
        // A real probe that heats up is warned about, and so is any other sensor.
        assert!(feed(&[60.0, 70.0, 80.0], "AUXTIN0").color(80.0) == WARM);
        assert!(feed(&[80.0; 40], "CPUTIN").color(80.0) == WARM);
        assert!(!feed(&[26.0; 40], "AUXTIN3").probably_not_connected());
    }

    /// Power needs two samples, so it arrives after the temperature. Two headings with the same
    /// name share one open/closed state, and then neither can be folded.
    #[test]
    fn a_late_sensor_joins_its_group() {
        let mut rows = vec![];
        update_rows(&mut rows, vec![reading("Processor", "Temperature", 50.0), reading("Disk 2", "Temperature", 40.0)]);
        update_rows(&mut rows, vec![reading("Processor", "Power", 30.0), reading("Processor", "Temperature", 60.0),
            reading("Disk 0", "Temperature", 30.0), reading("Disk 2", "Temperature", 41.0), reading("Processor", "Clock", 1.0)]);
        let order: Vec<_> = rows.iter().map(|r| (r.a.group.as_str(), r.a.name.as_str())).collect();
        assert_eq!(order, [("Processor", "Power"), ("Processor", "Temperature"), ("Processor", "Clock"), ("Disk 0", "Temperature"), ("Disk 2", "Temperature")]);
        let t = &rows[1];
        assert_eq!((t.min, t.max, t.n), (50.0, 60.0, 2));
        update_rows(&mut rows, vec![reading("Disk 0", "Temperature", 30.0)]);
        assert_eq!(rows.len(), 1);
    }
}
