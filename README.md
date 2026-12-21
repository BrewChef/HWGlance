# Maskinblikk

Ryddig oversikt over maskinvaren i PC-en, med sensorer, søk og rapport. Skrevet i Rust.
Virker på Linux i dag. Windows og macOS er planlagt.

## Installere (Ubuntu 24.04 eller nyere, 64-bit)

Last ned `.deb`-filen fra [siste utgave](https://github.com/BrewChef/maskinblikk/releases/latest), og kjør i nedlastingsmappen:

    sudo apt install ./maskinblikk_*_amd64.deb

Avinstaller med `sudo apt remove maskinblikk`.

## Bruk

Start fra menyen, eller kjør i terminalen (også over SSH):

    maskinblikk --tekst

`--html` og `--json` skriver rapport. Serienumre, IP- og MAC-adresser skjules uten `--vis-private`.

Mangler vifter og spenninger, er driveren for hovedkortets sensorbrikke trolig ikke lastet.
På mange hovedkort hjelper `sudo modprobe nct6775`.

## Personvern

Appen spør GitHub ved oppstart om det finnes en ny versjon. Ingen opplysninger om maskinen sendes.
`--uten-nett` slår av sjekken.

## Bygge selv

Krever Rust 1.95 eller nyere:

    sudo apt install rustup build-essential
    rustup default stable
    cargo run --release

`pakke/bygg-deb.sh` lager installasjonspakken.

- `src/modell.rs`: felles datamodell
- `src/samle/`: én innsamler per operativsystem. `linux.rs` leser /proc, /sys og udev uten root
- `src/vindu.rs`: grensesnittet (egui)
- `src/rapport.rs`: tekst, HTML og JSON
- `src/oppdatering.rs`: versjonssjekken

`MASKINBLIKK_ROT=/en/mappe` leser fra et annet rottre, til testing.

## Lisens

[GPL v3](LICENSE) eller nyere. Sprer du en endret utgave, må kildekoden følge med under samme lisens.
