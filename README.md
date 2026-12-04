# CoolerControl plugin for the Corsair ONE i600

fixes the fans on corsair one i600

## Why the fans are loud

The i600's fans are run by a cooling controller (USB `1b1c:0d27`, "Corsair one i500
cooling system"). The fan curve lives in the controller's firmware, but the firmware needs
the PC to report the CPU and GPU temperatures. On Windows, Corsair's *CorsairOneDashboard*
does this in the background. With no temperature reports, the controller assumes the worst
and runs every fan at 100%.

This plugin sends the same temperature reports twice a second, so the controller's own
curve takes over. liquidctl, OpenLinkHub and iCUE don't support this controller, and the
motherboard fan headers can't slow these fans.

## Install

You need CoolerControl, installed and running.

**Arch / CachyOS / Manjaro:** build the included package (an AUR package is planned):

```sh
git clone https://github.com/OWNER/coolercontrol-corsair-one-i600
cd coolercontrol-corsair-one-i600/packaging
makepkg -si
```

**From source** (needs Rust and `protoc`, e.g. `sudo pacman -S rust protobuf`,
`sudo apt install cargo protobuf-compiler`, or `sudo dnf install cargo protobuf-compiler`):

```sh
git clone https://github.com/OWNER/coolercontrol-corsair-one-i600
cd coolercontrol-corsair-one-i600
make
sudo make install
```

`make install` copies the plugin to `/var/lib/coolercontrol/plugins/corsair-one-i600/` and
restarts CoolerControl. The fans should calm down within a few seconds.

To remove it: `sudo make uninstall`.

## What you'll see in CoolerControl

A device called **Corsair ONE i600 Cooling** with two temperatures: the CPU and GPU values
being sent to the controller. There are no fan sliders. This controller takes no fan
speeds from the PC: it sets them itself from the temperatures, like on Windows.


## Troubleshooting

```sh
systemctl status cc-plugin-corsair-one-i600   # the plugin's service, run by CoolerControl
journalctl -u cc-plugin-corsair-one-i600 -b    # the plugin's log
journalctl -u coolercontrold -b | grep -i corsair
lsusb | grep 1b1c:0d27                     # is the controller there?
```

Temperatures come from `coretemp` (CPU) and `nvidia-smi` (GPU; falls back to the
`nouveau`/`amdgpu` hwmon sensor).

**Not using CoolerControl?** `corsair-one-i600 --feed-only` only feeds the controller; see
`contrib/corsair-one-i600-standalone.service`.

## Tested on

| Model | Controller | OS | CoolerControl |
| --- | --- | --- | --- |
| Corsair ONE i600 (Core Ultra 7 270K, RTX 5070) | `1b1c:0d27` | CachyOS, kernel 7.3 | 5.1.1 |

Other Corsair ONE models with the same controller ID will probably work too. Please open
an issue with your results.

## License

GPL-3.0-or-later. Includes CoolerControl's plugin API definitions (`proto/`), also
GPL-3.0-or-later. Not affiliated with or endorsed by Corsair.
