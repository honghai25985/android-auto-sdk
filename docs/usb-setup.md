# USB setup

This guide explains how to give a user access to a phone over USB on Linux, and how to switch the phone to accessory mode with the example application. Accessory mode is the USB mode that Android Open Accessory (AOA) defines for connected devices such as head units. The guide is for developers and testers.

## Table of Contents

- [Prerequisites](#prerequisites)
- [Assumptions](#assumptions)
- [Find the USB ID of the phone](#find-the-usb-id-of-the-phone)
- [Allow access to the phone](#allow-access-to-the-phone)
- [Switch the phone to accessory mode](#switch-the-phone-to-accessory-mode)
- [Errors](#errors)
- [Troubleshooting](#troubleshooting)
- [Need to Confirm](#need-to-confirm)
- [Related documents](#related-documents)

## Prerequisites

- An Android phone with Android Auto, and a USB data cable. A charge-only cable does not work.
- A checkout of this repository and the Rust toolchain on the host, from [Install on the host](setup.md#install-on-the-host).
- The `lsusb` command, which many distributions ship in the package `usbutils`.
- Administrator rights (`sudo`) to add a udev rule. udev is the Linux service that sets the access rights of devices.

## Assumptions

- The computer runs Linux with udev and systemd-logind, and you are logged in at the computer itself. The `uaccess` tag in the udev rule gives access to that user only.
- Only one phone is connected. In accessory mode, phones cannot be told apart by their USB ID.
- The procedure has been run with one phone: a Samsung Galaxy A20 (Android 11) on a Debian-based distribution. See the [TC-900 record](verification.md#manual-test-cases).

## Find the USB ID of the phone

A USB ID has the form `vvvv:pppp`: the vendor ID and the product ID, each with four hexadecimal digits.

1. Disconnect the phone and run:

   ```bash
   lsusb
   ```

2. Connect the phone, unlock it and run `lsusb` again.
3. Find the new line. The value after `ID` is the USB ID of the phone.

The product ID can change with the USB mode of the phone, such as charging or file transfer. Repeat these steps after you change the mode.

## Allow access to the phone

The phone uses two vendor IDs: its own before the switch, and `18d1` in accessory mode. The rule must cover both.

1. Create the file `/etc/udev/rules.d/70-android-auto.rules` as administrator with this content. Replace `vvvv` with the vendor ID of the phone, in lowercase:

   ```text
   SUBSYSTEM=="usb", ENV{DEVTYPE}=="usb_device", ATTR{idVendor}=="vvvv", TAG+="uaccess"
   SUBSYSTEM=="usb", ENV{DEVTYPE}=="usb_device", ATTR{idVendor}=="18d1", TAG+="uaccess"
   ```

   The rule applies to every device of these vendors. The number in the file name must be lower than **73**, because systemd processes the `uaccess` tag in its own file `73-seat-late.rules`.

2. Load the rule:

   ```bash
   sudo udevadm control --reload
   ```

3. Disconnect the phone and connect it again. The rule applies to newly connected devices.

To undo this, delete the file and repeat steps 2 and 3.

## Switch the phone to accessory mode

> [!WARNING]
> The command sends vendor-specific USB requests to the device that you name. Check the ID first. Do not use the ID of another device, such as a disk.

1. Disconnect the phone, connect it again and unlock it. A phone that is still in accessory mode from an earlier run would be opened without the switch, so the check would pass without testing it.
2. Run `lsusb` and read the USB ID of the phone again. It must not be `18d1:2d00` or `18d1:2d01`.
3. In the repository root, run this command with the USB ID of the phone:

   ```bash
   cargo run -p aa-example -- probe --device vvvv:pppp
   ```

   If a device in accessory mode is already connected, the command opens that device and does not send the requests. Otherwise it asks the phone to switch, and then waits up to **10 seconds** for it to come back.

4. On success, the command prints the new USB ID and ends with exit status `0`:

   ```text
   accessory open: 18d1:2d00
   ```

   The ID is `18d1:2d01` if USB debugging is enabled on the phone.

5. Run `lsusb` immediately after the command ends. The list should contain the printed ID.

Disconnect the phone when you finish. See item 4 in [Need to Confirm](#need-to-confirm).

## Errors

The command prints errors to standard error. The exit status is `1` for a USB error and `2` for a wrong command line.

| Message | Meaning | Action |
|---|---|---|
| `USB permission denied; check the udev rules of the device` | The user has no write access to the phone. | Check both vendor IDs in the [udev rule](#allow-access-to-the-phone), then reconnect the phone. |
| `no USB device found` | No connected device has the given ID, and none is in accessory mode. | [Find the ID](#find-the-usb-id-of-the-phone) again. |
| `device does not support accessory mode` | The device does not answer as AOA defines. | Check that the ID belongs to the phone. |
| `phone did not reconnect in accessory mode in time` | The phone did not appear in accessory mode within **10 seconds**. The start request may also have failed. | Unlock and reconnect the phone, then try again. |
| `USB operation failed: ...` | Another USB failure. The text after the colon gives the reason, such as a device that another program uses. | Close other programs that use the phone, then reconnect it. |

## Troubleshooting

- **Permission is denied only after about 10 seconds.** The phone switched, or was already in accessory mode, but the computer has no access to it in accessory mode. Check that the udev rule has a line for `18d1` as well as one for the vendor ID of the phone.
- **The phone is not found, although it worked before.** The product ID changes with the USB mode. Run `lsusb` directly before the command and use the ID that it shows.
- **The command succeeds, but it is not clear that the phone switched.** Disconnect the phone, connect it again and check with `lsusb` that it shows its own ID. Then repeat the command.
- **`lsusb` does not show the accessory ID after a success.** Run `lsusb` immediately after the command. See item 5 in [Need to Confirm](#need-to-confirm).

## Need to Confirm

1. Whether the procedure works with other phones and Android versions. It has run with one phone only. Run it with your phone.
2. Whether the udev rule gives access on other Linux distributions. It is recorded as working on one Debian-based distribution only. Check it on the target distribution.
3. Whether **10 seconds** is long enough for other phones to come back. It was enough for the tested phone; the time was not measured. Check it with the phones you use.
4. Whether disconnecting the phone always ends accessory mode. The check for a real switch depends on it. Compare the output of `lsusb` before and after with a phone.
5. How long the phone stays in accessory mode after the command ends. After a session of `run` ended, one phone stayed in that mode for at least **15 minutes**. This limits how late `lsusb` can show the accessory ID. Check with a phone.

## Related documents

- [Architecture: AOA setup](architecture.md#ds-04-aoa-setup)
- [Running the example application](running.md)
- [Verification](verification.md)
- [AOA protocol](https://source.android.com/docs/core/interaction/accessories/aoa)
