use crate::{modell::*, oppdatering, rapport, samle};
use eframe::egui::{self, Color32, RichText};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

const AKSENT: Color32 = Color32::from_rgb(64, 190, 172);
const VARM: Color32 = Color32::from_rgb(240, 170, 70);
const HET: Color32 = Color32::from_rgb(240, 95, 85);

enum Melding {
    Maskinvare(Vec<Seksjon>),
    NyVersjon(oppdatering::Ny),
    Puls { sensorer: Vec<Avlesning>, oppetid: Option<String>, egen: Option<(u64, f64)> },
}

#[derive(Clone, Copy, PartialEq)]
enum Side { Oversikt, Sensorer, Seksjon(usize), Enhet(usize, usize) }

struct Rad { a: Avlesning, min: f64, maks: f64, sum: f64, n: u32, fersk: bool }

struct App {
    rx: Receiver<Melding>,
    hw: Vec<Seksjon>,
    rader: Vec<Rad>,
    side: Side,
    private: bool,
    sok: String,
    status: String,
    egen: Option<(u64, f64)>,
    ny: Option<oppdatering::Ny>,
}

pub fn start(nett: bool) -> eframe::Result {
    let valg = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1080.0, 720.0])
            .with_min_inner_size([680.0, 420.0]).with_app_id("maskinblikk")
            .with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../ikon.png")).expect("gyldig ikon")),
        ..Default::default()
    };
    eframe::run_native("Maskinblikk", valg, Box::new(|cc| {
        cc.egui_ctx.set_theme(egui::Theme::Dark);
        cc.egui_ctx.all_styles_mut(|s| {
            for f in s.text_styles.values_mut() { f.size *= 1.15; }
            s.spacing.item_spacing = egui::vec2(8.0, 6.0);
            s.visuals.selection.bg_fill = Color32::from_rgb(28, 92, 84);
            s.visuals.override_text_color = Some(Color32::from_gray(225));
        });
        let (tx, rx) = channel();
        let ctx = cc.egui_ctx.clone();
        if nett {
            let (tx, ctx) = (tx.clone(), ctx.clone());
            std::thread::spawn(move || {
                if let Some(n) = oppdatering::sjekk() {
                    let _ = tx.send(Melding::NyVersjon(n));
                    ctx.request_repaint();
                }
            });
        }
        // Egen tråd: enkelte sensorer (og nvidia-smi) er trege og skal ikke fryse vinduet.
        std::thread::spawn(move || {
            if tx.send(Melding::Maskinvare(samle::samle())).is_err() { return; }
            ctx.request_repaint();
            let mut s = samle::Sensorer::default();
            s.les();
            let mut egen = samle::Egen::default();
            egen.les();
            loop {
                std::thread::sleep(Duration::from_secs(1));
                if tx.send(Melding::Puls { sensorer: s.les(), oppetid: samle::oppetid(), egen: egen.les() }).is_err() { return; }
                ctx.request_repaint();
            }
        });
        Ok(Box::new(App { rx, hw: vec![], rader: vec![], side: Side::Oversikt, private: false,
            sok: String::new(), status: String::new(), egen: None, ny: None }))
    }))
}

impl App {
    fn hent(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Melding::Maskinvare(h) => self.hw = h,
                Melding::NyVersjon(n) => self.ny = Some(n),
                Melding::Puls { sensorer: v, oppetid, egen } => {
                    self.egen = egen;
                    let felt = self.hw.iter_mut().flat_map(|s| &mut s.enheter).flat_map(|e| &mut e.felt);
                    if let (Some(f), Some(o)) = (felt.into_iter().find(|f| f.navn == "Oppetid"), oppetid) { f.verdi = o; }
                    self.rader.iter_mut().for_each(|r| r.fersk = false);
                    for a in v {
                        match self.rader.iter_mut()
                            .find(|r| !r.fersk && r.a.gruppe == a.gruppe && r.a.navn == a.navn && r.a.enhet == a.enhet) {
                            Some(r) => {
                                r.min = r.min.min(a.verdi);
                                r.maks = r.maks.max(a.verdi);
                                r.sum += a.verdi;
                                r.n += 1;
                                r.fersk = true;
                                r.a = a;
                            }
                            None => self.rader.push(Rad { min: a.verdi, maks: a.verdi, sum: a.verdi, n: 1, fersk: true, a }),
                        }
                    }
                    self.rader.retain(|r| r.fersk); // f.eks. USB-disk som er koblet fra
                }
            }
        }
    }

    fn lagre(&mut self, type_: &str) {
        let av: Vec<Avlesning> = self.rader.iter().map(|r| r.a.clone()).collect();
        let t = if type_ == "html" { rapport::html(&self.hw, &av, self.private) }
            else { rapport::json(&self.hw, &av, self.private) };
        let hjem = std::env::var("HOME").or(std::env::var("USERPROFILE")).unwrap_or(".".into());
        let fil = std::path::Path::new(&hjem).join(format!("maskinblikk-rapport.{type_}"));
        self.status = match std::fs::write(&fil, t) {
            Ok(()) => format!("Lagret: {}", fil.display()),
            Err(e) => format!("Kunne ikke lagre: {e}"),
        };
    }

    fn felttabell(&self, ui: &mut egui::Ui, id: impl std::hash::Hash + std::fmt::Debug, e: &Enhet) {
        egui::Grid::new(id).num_columns(2).striped(true).spacing([24.0, 7.0]).min_col_width(190.0).show(ui, |ui| {
            for f in &e.felt {
                ui.label(RichText::new(&f.navn).color(Color32::from_gray(160)));
                ui.horizontal_wrapped(|ui| {
                    ui.set_min_width(ui.available_width()); // stripene i full bredde
                    let t = RichText::new(rapport::vis(f, self.private));
                    let skjult = f.privat && !self.private;
                    ui.label(if skjult { t.weak() } else { t });
                });
                ui.end_row();
            }
        });
    }

    fn oversikt(&mut self, ui: &mut egui::Ui) {
        ui.heading("Oversikt");
        ui.add_space(8.0);
        if self.hw.is_empty() { ui.spinner(); return; }
        let mut ny = None;
        egui::Grid::new("oversikt").num_columns(2).striped(true).spacing([24.0, 12.0]).min_col_width(140.0).show(ui, |ui| {
            for (i, s) in self.hw.iter().enumerate() {
                if ui.link(RichText::new(&s.navn).color(AKSENT)).clicked() { ny = Some(Side::Seksjon(i)); }
                ui.horizontal_wrapped(|ui| {
                    ui.set_min_width(ui.available_width()); // stripene i full bredde
                    ui.label(&s.kort);
                });
                ui.end_row();
            }
        });
        // Én temperatur per enhet: hovedføleren når vi kjenner den, ellers den høyeste.
        // Hovedkortbrikker har ofte innganger uten føler, som viser tilfeldige tall.
        let mut t: Vec<&Rad> = vec![];
        for r in self.rader.iter().filter(|r| r.a.enhet == "°C") {
            match t.iter_mut().find(|x| x.a.gruppe == r.a.gruppe) {
                Some(x) => {
                    let (ny, gml) = (hovedfoler(&r.a.navn), hovedfoler(&x.a.navn));
                    if ny && !gml || ny == gml && r.a.verdi > x.a.verdi { *x = r }
                }
                None => t.push(r),
            }
        }
        t.sort_by_key(|r| ["Prosessor", "Grafikk", "Hovedkort", "Disk", "Minne"].iter()
            .position(|p| r.a.gruppe.starts_with(p)).unwrap_or(9));
        let last = |g: &str| {
            let finn = |g: &str, n: &str| self.rader.iter().find(|r| r.a.gruppe == g && r.a.navn == n)
                .map(|r| r.a.format(r.a.verdi));
            let l = if g.starts_with("Prosessor") { finn("Belastning", "Prosessor") } else { finn(g, "Belastning") };
            let w = finn(g, "Effekt").or(finn(g, "Effekt 1"));
            [l.map(|l| format!("{l} last")), w].into_iter().flatten().map(|x| format!("  ·  {x}")).collect::<String>()
        };
        ui.add_space(20.0);
        ui.label(RichText::new("Temperaturer nå").strong().size(17.0));
        ui.add_space(4.0);
        if t.is_empty() { ui.weak("Ingen temperatursensorer funnet."); }
        egui::Grid::new("temp").num_columns(2).striped(true).spacing([24.0, 8.0]).min_col_width(140.0).show(ui, |ui| {
            for r in t {
                ui.label(RichText::new(r.a.format(r.a.verdi)).strong().size(17.0).color(farge(&r.a, r.a.verdi)));
                ui.label(format!("{}{}", r.a.gruppe, last(&r.a.gruppe)));
                ui.end_row();
            }
        });
        if let Some(n) = ny { self.side = n; }
    }

    fn sensorside(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading("Sensorer");
            if ui.button("Nullstill min/maks").clicked() {
                for r in &mut self.rader { r.min = r.a.verdi; r.maks = r.a.verdi; r.sum = r.a.verdi; r.n = 1; }
            }
        });
        ui.add_space(8.0);
        if self.rader.is_empty() { ui.spinner(); return; }
        let mut i = 0;
        while i < self.rader.len() {
            let g = self.rader[i].a.gruppe.clone();
            let slutt = i + self.rader[i..].iter().take_while(|r| r.a.gruppe == g).count();
            egui::CollapsingHeader::new(RichText::new(&g).color(AKSENT).strong()).default_open(g != TRAADLAST && g != TRAADFREKVENS).show(ui, |ui| {
                egui::Grid::new(("sensor", &g)).num_columns(5).striped(true).spacing([20.0, 5.0]).min_col_width(95.0).show(ui, |ui| {
                    for h in ["Sensor", "Nå", "Min", "Maks", "Snitt"] { ui.weak(h); }
                    ui.end_row();
                    for r in &self.rader[i..slutt] {
                        ui.scope(|ui| {
                            ui.set_width(210.0);
                            ui.add(egui::Label::new(&r.a.navn).truncate());
                        });
                        for (nr, v) in [r.a.verdi, r.min, r.maks, r.sum / r.n as f64].into_iter().enumerate() {
                            let t = RichText::new(r.a.format(v)).color(farge(&r.a, v));
                            ui.label(if nr == 0 { t.strong() } else { t });
                        }
                        ui.end_row();
                    }
                });
            });
            i = slutt;
        }
    }

    fn meny(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.add(egui::TextEdit::singleline(&mut self.sok).hint_text("Søk etter enhet").desired_width(f32::INFINITY));
        ui.add_space(4.0);
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.selectable_value(&mut self.side, Side::Oversikt, "Oversikt");
            ui.selectable_value(&mut self.side, Side::Sensorer, "Sensorer");
            ui.separator();
            let sok = self.sok.to_lowercase();
            for (i, s) in self.hw.iter().enumerate() {
                let treff = |e: &Enhet| sok.is_empty() || s.navn.to_lowercase().contains(&sok)
                    || e.navn.to_lowercase().contains(&sok)
                    || e.felt.iter().any(|f| !f.privat && f.verdi.to_lowercase().contains(&sok));
                if !s.enheter.iter().any(treff) { continue; }
                if s.enheter.len() == 1 {
                    // Ingen pil når det ikke er noe å dele opp. Innrykket holder navnene på linje.
                    ui.horizontal(|ui| {
                        ui.add_space(ui.spacing().indent);
                        ui.selectable_value(&mut self.side, Side::Seksjon(i), &s.navn);
                    });
                    continue;
                }
                let id = ui.make_persistent_id(("tre", i));
                let mut st = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false);
                if !sok.is_empty() { st.set_open(true); }
                st.show_header(ui, |ui| {
                    ui.selectable_value(&mut self.side, Side::Seksjon(i), &s.navn);
                }).body(|ui| {
                    for (j, e) in s.enheter.iter().enumerate().filter(|(_, e)| treff(e)) {
                        let r = ui.add(egui::Button::selectable(self.side == Side::Enhet(i, j), &e.navn).truncate());
                        if r.clicked() { self.side = Side::Enhet(i, j); }
                    }
                });
            }
        });
    }
}

fn hovedfoler(navn: &str) -> bool {
    ["SYSTIN", "System", "Motherboard", "Composite", "Tctl", "Package id 0", "edge"].contains(&navn)
}

fn farge(a: &Avlesning, v: f64) -> Color32 {
    if a.enhet != "°C" { return Color32::from_gray(225); }
    let g = a.grense.unwrap_or(95.0);
    if v >= g - 5.0 { HET } else if v >= g - 20.0 { VARM } else { Color32::from_gray(225) }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        self.hent();
        egui::Panel::bottom("bunn").show(ui, |ui| {
            ui.add_space(3.0);
            ui.horizontal(|ui| {
                if ui.button("Lagre HTML-rapport").clicked() { self.lagre("html"); }
                if ui.button("Lagre JSON").clicked() { self.lagre("json"); }
                ui.checkbox(&mut self.private, "Vis serienumre og adresser");
                ui.weak(&self.status);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some((_, k)) = samle::klokke() { ui.label(k); }
                    if let Some((m, c)) = self.egen {
                        ui.add_space(12.0);
                        ui.weak(format!("Maskinblikk {}: {:.0} MB, {} % CPU", env!("CARGO_PKG_VERSION"), m as f64 / 1e6, format!("{c:.1}").replace('.', ",")))
                            .on_hover_text("Appens eget forbruk. CPU er andel av hele prosessoren.");
                    }
                    if let Some(n) = &self.ny {
                        ui.add_space(12.0);
                        ui.hyperlink_to(RichText::new(format!("Ny versjon: {}", n.versjon)).color(VARM), &n.side);
                    }
                });
            });
            ui.add_space(3.0);
        });
        egui::Panel::left("meny").default_size(290.0).min_size(180.0).show(ui, |ui| self.meny(ui));
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).id_salt(match self.side {
                Side::Oversikt => (0, 0), Side::Sensorer => (1, 0), Side::Seksjon(i) => (2, i), Side::Enhet(i, j) => (3 + i, j),
            }).show(ui, |ui| match self.side {
                Side::Oversikt => self.oversikt(ui),
                Side::Sensorer => self.sensorside(ui),
                Side::Seksjon(i) => {
                    let s = &self.hw[i];
                    ui.heading(&s.navn);
                    for (j, e) in s.enheter.iter().enumerate() {
                        ui.add_space(12.0);
                        if e.navn != s.navn {
                            ui.label(RichText::new(&e.navn).strong().size(17.0).color(AKSENT));
                        }
                        self.felttabell(ui, (i, j), e);
                    }
                }
                Side::Enhet(i, j) => {
                    let e = &self.hw[i].enheter[j];
                    ui.heading(&e.navn);
                    ui.add_space(8.0);
                    self.felttabell(ui, (i, j), e);
                }
            });
        });
    }
}
