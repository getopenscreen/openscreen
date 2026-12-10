# OpenScreen #1771 Vivo Wayland QA is blocked at lease provisioning

The requested comparison is base 2c3b6088aba3d803617678ef905c5553c0d5f4bb and official head ad96e9176a580f92a4cc58f9291767ea47bcd55e. The [preceding report](https://github.com/getopenscreen/openscreen/blob/f9fd63b5/qa-1771-vivo-first-frame.md) identifies workflow 48542110102 as the source of the head AppImage and records a prior CLI preflight rejection with about 15 MB available. Repository code checks for 500 MiB available on the recordings filesystem. No storage capacity was measured on Vivo in this run.

Three lease attempts, including one after releasing the reservation, failed during remote checkout with "unable to write file design/openscreen-editor.html". The cause of the write failure is unverified. The scoped driver doctor reported X11 :191 at 1280×720 and no Wayland display. No app interaction or capture was attempted after the lease refusal.

No builds ran. The software Wayland GUI and CLI comparison, PipeWire producer and consumer negotiation, shared-memory sampling through stream activation, Studio playback, export and rendering performance remain unverified. Physical Wayland and hardware GPU coverage are also pending. Evidence remains todo. The draft and its branch were left unchanged.
