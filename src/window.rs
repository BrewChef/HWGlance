use crate::lang::{self, dec, tr, trf};
use crate::{collect, model::*, report, update};
use eframe::egui::{self, Color32, RichText};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

const ACCENT: Color32 = Color32::from_rgb(64, 190, 172);
const WARM: Color32 = Color32::from_rgb(240, 170, 70);
const HOT: Color32 = Color32::from_rgb(240, 95, 85);

enum Message {
    Hardware(Vec<Section>),
    NewRelease(update::Release),
    Pulse { sensors: Vec<Reading>, uptime: Option<String>, own: Option<(u64, f64)>, hints: Vec<Hint> },
}

#[derive(Clone, Copy, PartialEq)]
enum Page { Overview, Sensors, Section(usize), Device(usize, usize) }

struct Row { a: Reading, min: f64, max: f64, sum: f64, n: u32, fresh: bool }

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
}

pub fn start(network: bool) -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1080.0, 720.0])
            .with_min_inner_size([680.0, 420.0]).with_app_id("hwglance")
            .with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../icon.png")).expect("valid icon")),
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
            let mut own = collect::SelfUsage::default();
            own.read();
            loop {
                let _ = woken.recv_timeout(Duration::from_secs(1));
                if lang::get() != language {
                    language = lang::get();
                    if tx.send(Message::Hardware(collect::collect())).is_err() { return; }
                }
                if tx.send(Message::Pulse { sensors: s.read(), uptime: collect::uptime(), own: own.read(), hints: collect::hints() }).is_err() { return; }
                ctx.request_repaint();
            }
        });
        Ok(Box::new(App { rx, hw: vec![], rows: vec![], page: Page::Overview, show_private: false,
            search: String::new(), status: String::new(), own: None, hints: vec![], new_release: None, wake }))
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
                Message::Pulse { sensors: v, uptime, own, hints } =>
 {
                    self.own = own;
                    self.hints = hints;
                    let fields = self.hw.iter_mut().flat_map(|s| &mut s.devices).flat_map(|e| &mut e.fields);
                    if let (Some(f), Some(o)) = (fields.into_iter().find(|f| f.name == tr("Uptime")), uptime) { f.value = o; }
                    self.rows.iter_mut().for_each(|r| r.fresh = false);
                    for a in v {
                        match self.rows.iter_mut()
                            .find(|r| !r.fresh && r.a.group == a.group && r.a.name == a.name && r.a.unit == a.unit) {
                            Some(r) => {
                                r.min = r.min.min(a.value);
                                r.max = r.max.max(a.value);
                                r.sum += a.value;
                                r.n += 1;
                                r.fresh = true;
                                r.a = a;
                            }
                            None => self.rows.push(Row { min: a.value, max: a.value, sum: a.value, n: 1, fresh: true, a }),
                        }
                    }
                    self.rows.retain(|r| r.fresh); // e.g. a USB disk that was unplugged
                }
            }
        }
    }

    fn save(&mut self, kind: &str) {
        let readings: Vec<Reading> = self.rows.iter().map(|r| r.a.clone()).collect();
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
        for r in self.rows.iter().filter(|r| r.a.unit == "°C") {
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
                ui.label(RichText::new(r.a.format(r.a.value)).strong().size(17.0).color(color(&r.a, r.a.value)));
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
                            ui.set_width(210.0);
                            ui.add(egui::Label::new(&r.a.name).truncate());
                        });
                        for (nr, v) in [r.a.value, r.min, r.max, r.sum / r.n as f64].into_iter().enumerate() {
                            let t = RichText::new(r.a.format(v)).color(color(&r.a, v));
                            ui.label(if nr == 0 { t.strong() } else { t });
                        }
                        ui.end_row();
                    }
                });
            });
            i = end;
        }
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
                state.show_header(ui, |ui| {
                    ui.selectable_value(&mut self.page, Page::Section(i), &s.name);
                }).body(|ui| {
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

fn is_main_probe(name: &str) -> bool {
    ["SYSTIN", "System", "Motherboard", "Composite", "Tctl", "Package id 0", "edge"].contains(&name)
}

fn color(a: &Reading, v: f64) -> Color32 {
    if a.unit != "°C" { return Color32::from_gray(225); }
    let g = a.limit.unwrap_or(95.0);
    if v >= g - 5.0 { HOT } else if v >= g - 20.0 { WARM } else { Color32::from_gray(225) }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        self.receive();
        egui::Panel::bottom("bottom").show(ui, |ui| {
            ui.add_space(3.0);
            ui.horizontal(|ui| {
                if ui.button(tr("Save HTML report")).clicked() { self.save("html"); }
                if ui.button(tr("Save JSON")).clicked() { self.save("json"); }
                ui.checkbox(&mut self.show_private, tr("Show serial numbers and addresses"));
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
                Page::Overview => (0, 0), Page::Sensors => (1, 0), Page::Section(i) => (2, i), Page::Device(i, j) => (3 + i, j),
            }).show(ui, |ui| match self.page {
                Page::Overview => self.overview(ui),
                Page::Sensors => self.sensor_page(ui),
                Page::Section(i) => {
                    let s = &self.hw[i];
                    ui.heading(&s.name);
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
                    ui.add_space(8.0);
                    self.field_table(ui, (i, j), e);
                }
            });
        });
    }
}
