# Corsair ONE i600 cooling controller protocol

Notes on how the controller is driven. Worked out from the publicly downloadable
*CorsairOneDashboard 3.1.15* package (Corsair's i600 support page) for interoperability.
No Corsair code is included in this repository.

## Device

- USB `1b1c:0d27`, product string "Corsair one i500 cooling system"
- One HID interface, vendor usage page `0xFF00`, interrupt IN/OUT endpoints of 64 bytes
- Report descriptor:
  - Feature report `0x20`, 64 bytes
  - Output report `0x20`, 64 bytes
  - Input report `0x21`, 63 bytes

A second device, `1b1c:0d18` "CORSAIR Lighting System", handles the RGB lighting and
isn't needed for fans.

## Temperature report (the only command needed)

The dashboard's `FanControlService` sends this every **500 ms**:

```
byte:  0     1     2    3    4    5    6    7    8..64
       0x20  0x03  CPU  CPU  CPU  GPU  GPU  GPU  0x00...
```

- `0x20` is the HID report ID, and `0x03` the command.
- `CPU` is the CPU package temperature and `GPU` the GPU temperature, in whole °C,
  each repeated three times.
- On Linux, write 65 bytes (report ID plus 64 data bytes) to the `/dev/hidrawN` node.

The firmware applies its own fan curve to these values. With no reports it runs all fans
at full speed. The service has no command that sets a fan speed directly.

## Other commands seen in the dashboard

| Bytes | Purpose (as far as known) |
| --- | --- |
| `20 01` | Presence check; the dashboard only tests that a reply arrives |
| `01 3F 10 FF`, `01 81`, `01 86`, `01 8F ...` | Lighting device |
| `01 83 00 00 00 13 00 ... 03 R G B 00 00 00` | Lighting colour |

The dashboard's `quietmode.xml` and `balancemode.xml` (fan curves keyed on temperature)
are parsed by the dashboard, but nothing found so far sends them to the controller.

## Motherboard fan header

The board's `CPU_FAN` header (Nuvoton NCT6687D, `nct6687` driver) reads a fixed
~3000 RPM, most likely the pump. Changing its PWM has no effect on the noise.
