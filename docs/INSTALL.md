# Installation

[Русский](INSTALL.ru.md)

## What you need

- Windows 11, 64-bit (x64), and administrator rights
- [Rust](https://rustup.rs). The right toolchain is downloaded on the first build
- [Visual Studio 2022 or its Build Tools](https://visualstudio.microsoft.com/downloads/) with "Desktop development with C++"
- [Windows SDK and WDK](https://learn.microsoft.com/windows-hardware/drivers/download-the-wdk), version 10.0.26100. The scripts look for exactly this version
- [LLVM](https://github.com/llvm/llvm-project/releases) in `C:\Program Files\LLVM`, or its `bin` folder in the `LIBCLANG_PATH` variable

## Install

1. **Build.** In PowerShell, in the project folder. This does not change the system:

   ```powershell
   powershell -ExecutionPolicy Bypass -File .\build.ps1
   ```

2. **Prepare the controller.** Close Steam and unplug the controller or its adapter. On an 8BitDo you can switch to X mode instead.
3. **Install.** In PowerShell opened **as administrator**, in the project folder:

   ```powershell
   powershell -ExecutionPolicy Bypass -File .\install.ps1
   ```

4. **Connect** the controller. On an 8BitDo, switch to Switch mode (S).

## Check

```powershell
powershell -ExecutionPolicy Bypass -File .\buttons.ps1
```

The script asks for each button in turn and shows what Windows received. `check.ps1` lists the devices and shows raw XInput presses.

## Update

Repeat all the steps. `install.ps1` replaces the previous version itself and puts it back if the installation fails.

## Remove

Unplug the controller (or switch an 8BitDo to X mode), then as administrator:

```powershell
powershell -ExecutionPolicy Bypass -File .\uninstall.ps1
```

The controller goes back to the standard Windows driver.

## If something does not work

**Games do not see the gamepad right after an update.** Disconnect the controller and connect it again. After some updates Windows creates the virtual gamepad only on the second connection.

**The buttons are wrong in a Steam game.** Steam Input replaces the controller with its own, so the driver's layout does not reach the game. Open the game's Properties > Controller and choose "Disable Steam Input". Gyro set up in Steam stops working in that game.

**A game reacts to buttons while another window is open.** Programs that read the controller directly decide for themselves whether to listen in the background. Look for such a setting in the game.

**"Switch the controller to X mode or turn it off first".** Windows cannot replace the driver while the controller is in use. Unplug it and run the script again.

**The 8BitDo turns off after switching from X to S mode.** This also happens with the standard Windows driver. Turn the controller on again.
