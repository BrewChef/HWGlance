# HWGlance

A tidy overview of the hardware in your PC, with live sensors, search and reports. Written in Rust.

Works on Linux today. Windows and macOS are planned. The interface is in English and Norwegian.

![HWGlance showing the overview page](docs/screenshot.png)

*Sample data*

## Install (Ubuntu 24.04 or newer, 64-bit)

Download the `.deb` file from the [latest release](https://github.com/BrewChef/hwglance/releases/latest), then run this in your download folder:

    sudo apt install ./hwglance_*_amd64.deb

Uninstall with `sudo apt remove hwglance`.

## Use

Start it from the menu, or run it in a terminal, which also works over SSH:

    hwglance --text

`--html` and `--json` print a report. Serial numbers, IP and MAC addresses are hidden unless you add `--show-private`.

No root access is needed. If a driver is missing, the overview says so and suggests a fix.
`modprobe` lasts until the next restart. To make it permanent, put the module name in a file, for example:

    echo nct6775 | sudo tee /etc/modules-load.d/nct6775.conf

## Privacy

At startup the app asks GitHub whether a newer version exists. Nothing about your machine is sent.
`--offline` turns this off.

## Build it yourself

Needs Rust 1.95 or newer:

    sudo apt install rustup build-essential
    rustup default stable
    cargo run --release

`packaging/build-deb.sh` builds the package.

- `src/model.rs`: the shared data model
- `src/collect/`: one collector per operating system. `linux.rs` reads /proc, /sys and udev
- `src/window.rs`: the interface (egui)
- `src/report.rs`: text, HTML and JSON
- `src/lang.rs` and `src/lang/`: languages. A new one is a single translation table
- `src/update.rs`: the version check

`HWGLANCE_ROOT=/some/dir` reads from another root tree, for testing.

## Contributing

Bug reports are most useful with the output of `hwglance --text` attached.

## License

[GPL v3](LICENSE) or later. If you distribute a modified version, its source code must come with it under the same license.
