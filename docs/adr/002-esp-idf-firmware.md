# ADR-002: ESP-IDF C firmware, not a XiaoZhi fork

**Status:** Accepted

## Context

The board currently runs a modified XiaoZhi `bread-compact-wifi` firmware. Its board initialization, pin map, and OLED driver are proven on the hardware, but its application layer is built around the XiaoZhi cloud protocol and a large feature set. The new firmware needs local WebSocket transport, a custom wake word, tight memory control, and no cloud dependency.

## Decision

Write a new **ESP-IDF v5.x C11** firmware. Reuse the verified pin map and the small hardware-init patterns (I2S simplex, SSD1306 I2C, button GPIOs), but do not fork the XiaoZhi application.

## Consequences

- More bring-up work in Phase 0/1 than forking a working firmware.
- Direct access to ESP-SR, `esp-tflite-micro`, NVS, OTA, and power management.
- Smaller, auditable image with no cloud protocol or unrelated dependencies.
- The working XiaoZhi flash image remains backed up as a reference and recovery path.

## Alternatives

- **Fork XiaoZhi:** faster board/UI bring-up, but inherits a cloud-centric C++ application, protocol code, and maintenance burden.
- **Arduino/PlatformIO:** convenient libraries, but weaker control over ESP-SR/TFLite integration and memory layout.
