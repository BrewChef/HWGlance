# Maskinblikk

Ryddig oversikt over maskinvaren, med sensorer, søk og rapport. Skrevet i Rust.

## Bygge

    sudo apt install rustup build-essential
    rustup default stable
    cargo run --release

Krever Rust 1.95 eller nyere.
I terminalen: `maskinblikk --tekst`, `--html` eller `--json`. Serienumre og adresser skjules uten `--vis-private`.

## Oppbygging

- `src/modell.rs`: felles datamodell
- `src/samle/linux.rs`: leser /proc, /sys og udev, uten root
- `src/samle/mod.rs`: velger innsamler. Windows og macOS har foreløpig bare en tom plassholder
- `src/vindu.rs`: grensesnittet (egui)
- `src/rapport.rs`: tekst, HTML og JSON

`MASKINBLIKK_ROT=/en/mappe` leser fra et annet rottre, til testing.
