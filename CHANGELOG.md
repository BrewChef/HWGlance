## 1.1.0

- HWGlance now runs on Macs, both with Apple Silicon and with Intel processors, from macOS 11
- Mac: the model, the processor with its performance and efficiency cores, memory, graphics, displays, disks, network, Bluetooth devices with battery level, sound, USB devices and battery health
- Mac: temperature, power, clock speeds and fans, without a password or a driver
- Mac: the Usage page, with memory counted as in Activity Monitor
- Mac: the Security page shows FileVault, System Integrity Protection, Gatekeeper and the firewall
- Mac: a warning on the overview when a disk is failing, the battery needs service or memory runs out

## 1.0.1

- An extra temperature input on the motherboard (AUXTIN) that is hot but never moves is now marked "probably not connected" and shown in grey instead of as a warning. If it starts to move, it is treated as a real temperature again. Point at an AUXTIN name for an explanation

## 1.0.0

- The menu on the left opens and closes when you click a name, not only the small arrow, just like the groups on the Sensors page

## 0.12.1

- Fixed: on the Sensors page the processor could appear twice, and neither of the two could be folded. Everything about one device is now in one group, and disks are listed together

## 0.12.0

- Windows: disk health on the Storage page: how much of the rated life is used, hours powered on, data written and errors, with a warning on the overview when a disk is wearing out or failing. NVMe disks show it at once; for SATA disks, press "Show health of all disks" and approve the Windows prompt. No extra driver is needed
- Windows: disk temperatures on the overview and the Sensors page
- Windows: new Security page with Secure Boot and its 2023 certificates, the security chip (TPM) and BitLocker for each drive
- Windows: the PCIe link of graphics cards, NVMe disks and other PCI devices, now and at most
- Windows: displays show resolution, refresh rate, the highest refresh rate, size and connection
- Windows: laptop batteries show health, capacity now and when new, and charge cycles
- Windows: the yearly version (such as 25H2) with the full build number, the install date, the processor's instruction sets and the date of the graphics driver

## 0.11.0

- Windows: the System page shows whether Windows is activated and your product key, so you have it before a reinstall. The key is hidden until you tick "Show serial numbers, keys and addresses", also in reports
- Windows: with a digital license, the System page says that no key is needed, instead of showing the general key Windows uses

## 0.10.0

- Windows: fan speeds, motherboard voltages and board temperatures from the motherboard's monitoring chip (Nuvoton NCT6796D–NCT6799D), through PawnIO after Show on the Usage page
- Asus boards get named fan headers (CPU fan, chassis fans, AIO pump) and the +5 V and +12 V rails
- HWGlance waits its turn with other monitoring programs (HWiNFO, LibreHardwareMonitor, motherboard tools) before it reads a chip

## 0.9.0

- Windows: processor temperature and power through the free PawnIO driver, for AMD Ryzen and Intel processors. Press Show on the Usage page and approve the Windows prompt; a small helper reads the values and stops when HWGlance closes
- Windows: AMD Ryzen also shows the temperature of each chiplet (CCD) on the Sensors page
- Windows: without PawnIO, the Usage page links to where it can be downloaded

## 0.8.1

- Windows: the Memory card shows the cache and the truly free memory, as Task Manager does
- Windows: disks on the Usage page show their maker, so you can tell which physical disk is which

## 0.8.0

- Windows: the processor's real clock speed, also when it boosts, instead of the rated speed
- Windows: graphics load and memory for every card (Intel, AMD and NVIDIA), from the same counters Task Manager uses
- The Usage page on Windows now shows built-in graphics, which borrow ordinary memory

## 0.7.1

- Each release now includes `SHA256SUMS`, so a download can be checked for completeness and changes

## 0.7.0

- Windows version, with an installer that also uninstalls from Settings
- On Windows the processor temperature, fans and voltages are marked as needing a driver, since Windows keeps them from ordinary programs

## 0.6.0

- New Usage page: processor, graphics, memory, disks, network and the most active programs, with the last minute as small graphs
- Values that need administrator rights are marked, with a button that asks for the password. Only a small read-only helper runs as administrator, and it stops when HWGlance closes
- First such value: the processor's power use

## 0.5.1

- Memory slots carry the names printed on the board, such as A2 and B2
- A hint when two memory modules share a channel, or sit in other slots than most boards recommend

## 0.5.0

- Memory slots are listed under the motherboard, with the module in each slot
- Memory modules are named by size, type and maker, and say which slot they sit in
- Disks are named by device, maker, size and type, and say what they are connected to
- Shorter names for network adapters and other devices
- The memory summary shows directly on the Memory page

## 0.4.1

- Copy buttons now put the command on the clipboard
- The new-version link opens in the browser
- Works with screen readers

## 0.4.0

- New name: HWGlance (previously Maskinblikk). The new package replaces the old one
- English and Norwegian. Follows the system language, with a switch in the bottom bar
- Tells you when a graphics, network or motherboard sensor driver is missing, and how to fix it
- New icon in the menu, taskbar and window

## 0.3.0

- Shows a link in the bottom bar when a new version is available
- `--version` and `--offline`

## 0.2.0

- Groups with a single device open directly
- The app's own memory and CPU usage, and a clock, in the bottom bar
- The main probe is shown in the temperature overview, with load and power for graphics
- Clearer names for memory modules, network adapters and disks
- Date and time in reports

## 0.1.0

- First version, for Linux
