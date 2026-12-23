# SwitchPad

[Русский](README.ru.md)

A Windows 11 driver for the Nintendo Switch Pro Controller (`057E:2009`) over USB, and for controllers that present themselves as one. It is written in Rust and ports the protocol of the Linux [`hid-nintendo`](https://github.com/torvalds/linux/blob/master/drivers/hid/hid-nintendo.c) driver.

Windows has no XInput support for this controller, so Game Bar, the Xbox app and most games ignore it. SwitchPad adds a virtual Xbox gamepad and keeps the original controller visible, so programs that read it directly (Steam, SDL games) still get its gyro.

> **Early version.** Made and tested with the **8BitDo Ultimate 2 Bluetooth**. There is no signed release: you build the driver yourself.

## Tested hardware

| | |
|---|---|
| Controller | **8BitDo Ultimate 2 Bluetooth**, Switch mode (S) |
| Connection | its own 2.4 GHz USB adapter ("8BitDo UM 2 Receiver") |
| What Windows sees | `USB\VID_057E&PID_2009`, "Pro Controller" |
| PC | one, Windows 11 Pro x64 |
| Checked | every button, both sticks, D-pad and triggers, rumble through XInput, Home, Game Bar, Hogwarts Legacy without Steam Input |

"Ultimate 2" is 8BitDo's name for the model. It has nothing to do with the Nintendo Switch 2, whose controllers are not supported.

**Not tested:** an original Nintendo Switch Pro Controller, a cable connection and controllers of other brands. They should work if Windows shows them as `057E:2009`. Reports are welcome.

## Status

| Feature | State |
|---|---|
| Buttons, sticks, D-pad and triggers through XInput | works |
| Home button, Game Bar, on-screen keyboard | works |
| Games without Steam Input | works (Hogwarts Legacy) |
| Gyro and rumble in SDL games | the game detects them, not yet confirmed in play |
| Rumble through XInput | works |
| Player lights show the number of the controller | work with one controller |
| Several controllers at once | implemented, not tested |
| Game Bar while Steam is running | not tested |
| Bluetooth connection to the PC, Joy-Cons, Switch 2 controllers | not supported |

## Buttons

Buttons follow their **labels**, as on a Switch. Linux maps them by position instead.

| Controller | Xbox |
|---|---|
| A, B, X, Y | A, B, X, Y |
| L, R, ZL, ZR | LB, RB, LT, RT (the triggers are on or off) |
| − , + | View, Menu |
| Home | Xbox button |
| Capture | not available in XInput |

To map by position, as on an Xbox gamepad, run this as administrator and reconnect the controller:

```powershell
powershell -ExecutionPolicy Bypass -File .\layout.ps1 Position
```

`Label` instead of `Position` brings the labels back. An update keeps the choice.

## Install

See the [installation guide](docs/INSTALL.md): what to install, how to build, install, check and remove the driver, and what to do when something does not work.

**What it changes on your PC:** `install.ps1` creates a certificate on your PC, adds it to the trusted root and trusted publisher stores of the machine, signs the driver with it and deletes the private key. Test mode is not needed. `uninstall.ps1` removes the driver and the certificate.

## How it works

One DLL serves two devices per controller in one user-mode (UMDF) process. It has no kernel code of its own. Each virtual gamepad finds its controller as its parent in the device tree, so several controllers do not mix.

| Device | Stack, top to bottom | Used by |
|---|---|---|
| Controller `USB\VID_057E&PID_2009` | MsHidUmdf > switchpad > WinUSB | Steam, SDL games |
| Virtual gamepad, a child of the controller | xinputhid > MsHidUmdf > switchpad | XInput games, Game Bar, Windows |

Both report `057E:2009`, because SDL skips an XInput gamepad when it already reads the same controller directly. This is meant to prevent double presses.

`xinputhid.sys` is part of Windows. It has to be listed in the `UpperFilters` property of the device: `Windows.Gaming.Input.dll` looks for it there to read the gamepad through XInput. With the `AddFilter` directive the property stays empty, and Game Bar opens but cannot be controlled.

| Folder | Contents |
|---|---|
| `core` | the protocol, without I/O or Windows calls, with tests |
| `driver` | the UMDF driver and its INF |

Places that differ from Linux on purpose are marked "Differs from Linux" in the code.

## Known limitations

- In the new web-based interface of the Xbox app (seen in 2701.1001.48.0), B selects and A goes back. It reads the controller through the browser engine, which orders the buttons of Nintendo controllers by position. Game Bar and the old interface of the app are not affected. While the app still includes the old interface, this command opens it: `Start-Process "shell:AppsFolder\Microsoft.GamingApp_8wekyb3d8bbwe!Microsoft.Xbox.AppL"`
- A game that reads both XInput and the controller itself may react to every press twice. SwitchPad does not hide the original controller, because Steam and SDL games would then lose its gyro.
- The two devices of a controller must run in the same process. If the driver keeps crashing, Windows may move them apart, and the virtual gamepad then stays silent.
- The package does not pass `infverif /h`, which Microsoft signing requires, because the INF refers to `xinputhid`.

## Development

```powershell
cargo test
cargo clippy --all-targets -- -D warnings
```

The Rust version is pinned in `rust-toolchain.toml`. GitHub runs the same checks and builds the package for every pull request.

`build.ps1 -SelfTest` followed by `selftest.ps1` checks Game Bar without touching the controller. Such a build lets any program press buttons, so do not keep it installed.

## Licence and credits

`driver` is GPL-3.0-or-later and `core` is GPL-2.0-or-later. The built driver combines both and is covered by GPL-3.0-or-later. The texts are in [LICENSES](LICENSES).

- Linux `hid-nintendo`: Daniel J. Ogorchock, Nadia Holmquist Pedersen, Emily Strickland, Ryan McClelland, Valve Software
- [Nintendo_Switch_Reverse_Engineering](https://github.com/dekuNukem/Nintendo_Switch_Reverse_Engineering): rumble tables and protocol notes
- [WinStadia](https://github.com/aisk/WinStadia) (GPL-3.0): the Xbox gamepad descriptor

This project is not affiliated with Nintendo, Microsoft, Valve or 8BitDo. Their names are used only to say what the driver works with. The software comes without any warranty.
