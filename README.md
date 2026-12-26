# HWGlance

A tidy overview of the hardware in your PC or Mac, with live sensors, search and reports. Written in Rust.

Works on Linux, Windows and macOS. The interface is in English and Norwegian.

![HWGlance showing the overview page](docs/screenshot.png)

*Sample data*

## Install (Ubuntu 24.04 or newer, 64-bit)

Download the `.deb` file from the [latest release](https://github.com/BrewChef/hwglance/releases/latest), then run this in your download folder:

    sudo apt install ./hwglance_*_amd64.deb

Uninstall with `sudo apt remove hwglance`.

## Install on Windows (10 or 11, 64-bit)

Download `hwglance-*-setup.exe` from the [latest release](https://github.com/BrewChef/HWGlance/releases/latest) and run it. It installs for your user only. Windows SmartScreen may warn about an unknown publisher the first time, because the program is not signed with a paid certificate: choose **More info**, then **Run anyway**. Uninstall from Settings → Apps.

Each release from 0.7.1 on includes `SHA256SUMS`, so you can check that a download is complete and unchanged. The release page shows how.

On Windows the processor temperature and power need the free [PawnIO](https://pawnio.eu) driver, which Windows requires before a program may read them. Install it once; then press **Show** on the Usage page and approve the Windows prompt. The same step shows fan speeds, motherboard voltages and board temperatures on boards with a Nuvoton NCT6796D–NCT6799D monitoring chip; HWGlance only reads from the chip and waits its turn with other monitoring programs. It includes only PawnIO's signed modules for AMD and Intel processors and for the motherboard chip (LGPL 2.1, see `packaging/windows/pawnio`).

## Install on a Mac (macOS 11 or newer, Apple Silicon and Intel)

Download `hwglance-*.dmg` from the [latest release](https://github.com/BrewChef/HWGlance/releases/latest), open it and drag HWGlance to **Applications**. The first time you open it, macOS says it cannot check the app, because it is not signed with a paid certificate. Go to **System Settings → Privacy & Security**, scroll down to **Security** and choose **Open Anyway**.

Temperature, power and fan speeds need no password or driver on a Mac. On Apple Silicon they come through the [macmon](https://github.com/vladkens/macmon) library (MIT).

## Use

Start it from the menu, or run it in a terminal, which also works over SSH:

    hwglance --text

On a Mac the program is inside the app: `/Applications/HWGlance.app/Contents/MacOS/hwglance --text`.

`--html` and `--json` print a report. Serial numbers, product keys, IP and MAC addresses are hidden unless you add `--show-private`.

On Windows the System page shows what you need before a reinstall: whether Windows is activated, and your product key. Tick **Show serial numbers, keys and addresses** to see it. With a digital license there is no key of your own to keep, and the page says so. A report saved while the box is ticked contains the key, so do not share that one.

The Storage page on Windows shows how worn each disk is and whether it reports errors. NVMe disks tell this to everyone; SATA disks only to administrators, so press **Show health of all disks** and approve the prompt. The Security page shows Secure Boot, the security chip (TPM) and BitLocker.

The Usage page shows what the machine is doing right now: processor, graphics, memory, disks, network and the most active programs.

No root access is needed. A few values, such as the processor's power use, need administrator rights. HWGlance marks them, and a button asks for your password through the system's own dialog. Only a small helper then runs as administrator: it reads a fixed list of values, takes no instructions from the window and stops when HWGlance closes. This needs `pkexec`, which the package recommends. If a driver is missing, the overview says so and suggests a fix.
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

`packaging/build-deb.sh` builds the Linux package, and `packaging/macos/build-dmg.sh` the Mac app (on a Mac).

- `src/model.rs`: the shared data model
- `src/collect/`: one collector per operating system. `linux.rs` reads /proc, /sys and udev, `windows.rs` reads WMI, `macos.rs` reads the IORegistry (`iokit.rs`) and system_profiler, `smc.rs` the sensors in Intel Macs, and `device.rs` asks devices directly. `smart.rs` reads disk health. `common.rs` holds what they share
- `src/window.rs`: the interface (egui)
- `src/report.rs`: text, HTML and JSON
- `src/lang.rs` and `src/lang/`: languages. A new one is a single translation table
- `src/update.rs`: the version check

`HWGLANCE_ROOT=/some/dir` reads from another root tree, for testing.

## Contributing

Bug reports are most useful with the output of `hwglance --text` attached.

## License

[GPL v3](LICENSE) or later. If you distribute a modified version, its source code must come with it under the same license.
