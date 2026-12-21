#![cfg_attr(windows, windows_subsystem = "windows")]
mod modell;
mod oppdatering;
mod rapport;
mod samle;
mod vindu;

const HJELP: &str = "Maskinblikk – oversikt over maskinvaren

  maskinblikk            åpner vinduet
  maskinblikk --tekst    skriver oversikten i terminalen (også over SSH)
  maskinblikk --html     skriver HTML-rapport til stdout
  maskinblikk --json     skriver JSON til stdout
  --vis-private          ta med serienumre, MAC- og IP-adresser
  --uten-nett            ikke se etter ny versjon ved oppstart
  --versjon              vis versjonsnummer";

fn main() {
    let arg: Vec<String> = std::env::args().skip(1).collect();
    let har = |a: &str| arg.iter().any(|x| x == a);
    if har("--versjon") || har("--version") {
        println!("maskinblikk {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if let Some(u) = arg.iter().find(|a| !["--tekst", "--html", "--json", "--vis-private", "--uten-nett"].contains(&a.as_str())) {
        println!("{HJELP}");
        std::process::exit(if u == "--hjelp" || u == "--help" || u == "-h" { 0 } else { 2 });
    }
    if har("--tekst") || har("--html") || har("--json") {
        let mut s = samle::Sensorer::default();
        s.les(); // CPU-last er en differanse og trenger to målinger
        std::thread::sleep(std::time::Duration::from_millis(500));
        let (hw, av, p) = (samle::samle(), s.les(), har("--vis-private"));
        let ut = if har("--html") { rapport::html(&hw, &av, p) }
            else if har("--json") { rapport::json(&hw, &av, p) }
            else { rapport::tekst(&hw, &av, p) };
        // Ikke krasj når utdata kuttes av f.eks. «| head».
        let _ = std::io::Write::write_all(&mut std::io::stdout(), ut.as_bytes());
        return;
    }
    if let Err(e) = vindu::start(!har("--uten-nett")) {
        eprintln!("Fikk ikke åpnet vindu: {e}\nUten skrivebord (f.eks. over SSH): kjør «maskinblikk --tekst».");
        std::process::exit(1);
    }
}
