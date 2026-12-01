# 3D-Printable Cube Enclosure — Specification

**Status:** Draft 0.1  
**Date:** 2026-12-01  
**Target:** XH-S3E-AI V1.0 voice terminal + 0.96″ OLED + external speaker  
**Modeling status:** Not modeled yet. This document is the CAD brief.

---

## 1. Summary

A compact, cube-shaped desktop enclosure that faces the user squarely. The OLED is
on the front, the ESP32-S3 board sits behind it, and the speaker is in a chamber on
the right side. The case is a two-part snap fit: a front shell and a rear cover.
There are no screws.

The design is intentionally simple: a 60 mm cube with slightly rounded vertical
edges, a flat front panel, a small display window, four front button caps, a
top/front microphone port, and a side speaker grille. The board is held by internal
rails and foam because the XH-S3E-AI PCB has no confirmed mounting holes.

---

## 2. Goals and non-goals

### Goals

- Fit the stock XH-S3E-AI V1.0 board, its 0.96″ OLED module, and the small external
  speaker.
- Present the OLED flat and directly toward the user.
- Keep all four tactile buttons usable: Vol+, Vol−, BOOT, RST.
- Allow USB-C power/flashing without opening the case.
- Give the microphone a clear acoustic path and keep it away from the speaker.
- Use a printable snap-fit rear cover, no screws or heat-set inserts.
- Print without supports on a common 220 × 220 mm FDM printer.
- Be serviceable: the rear cover can be removed without tools.
- Keep the visual design neutral enough to work with different display UIs.

### Non-goals

- Water/dust resistance.
- Battery, charging circuit, or power switch.
- Acoustic echo cancellation or a sealed speaker box.
- A tilt stand or wall mount. The front is vertical.
- A custom PCB or board modifications.
- A display bezel that hides the OLED module entirely; the module is retained
  behind the front panel.

---

## 3. Reference hardware

All dimensions in millimetres. Values marked **[verify]** must be checked with
calipers before the final print.

### 3.1 Main board — XH-S3E-AI V1.0

| Item | Nominal value | Notes |
|---|---:|---|
| PCB size | **39.0 H × 26.0 W** | Published product dimension; portrait orientation |
| PCB thickness | 1.6 | [verify] |
| Maximum component height | ≤ 10 | Board front, including buttons/connectors; [verify] |
| USB-C | Bottom edge, centre | Cable exits downward in this design |
| Vol+ | Top-left corner | Tactile switch on the front side; centre assumed at **x = −9.5, y = +17.5** [verify] |
| Vol− | Top-right corner | Centre assumed at **x = +9.5, y = +17.5** [verify] |
| BOOT | Bottom-left corner | Centre assumed at **x = −9.5, y = −17.5** [verify] |
| RST | Bottom-right corner | Centre assumed at **x = +9.5, y = −17.5** [verify] |
| I²C / UART header | Left edge | 8-pin 2.54 mm header; OLED wires route here |
| Speaker JST | Right edge | Short cable path to the right-side speaker bay |
| RGB LED | GPIO48 | No light pipe required in v0.1; optional later |
| Mounting holes | None confirmed | Board is captured by side rails + rear foam |

The board’s front face is the component side. In this design the component side
faces the user, behind the OLED module.

### 3.2 OLED module

| Item | Nominal value | Notes |
|---|---:|---|
| Module PCB | **24.7 W × 27.0 H** | 4-pin I²C module |
| Module thickness | 3.6 | Up to 8.0 allowed with header/wires; [verify] |
| Active area | **21.74 W × 10.86 H** | 128 × 64 |
| Active-area offset | **3.0 from module top** | Active area is toward the top; [verify] |
| Header | Bottom edge | 4 pins, 2.54 mm |
| Mounting | None required | Front window lip + 1 mm foam tape at the rear |

**Critical:** if the actual module has the active area centred instead of offset
toward the top, the window position must move before printing.

### 3.3 Speaker

| Item | Nominal value | Notes |
|---|---:|---|
| Speaker body | **20 H × 30 W × 10 D** | Small rectangular speaker supplied with the kit; [verify] |
| Maximum bay | 22 × 32 × 12 | Allow foam and wire clearance |
| Impedance | 8 Ω | Assumed |
| Connection | 2-pin JST on board right edge | No soldering required |

If the real speaker is round (for example 28 mm), do not force it into this bay;
change the speaker bay dimensions and grille pattern first.

---

## 4. External design

### 4.1 Overall geometry

| Parameter | Value |
|---|---:|
| Width (X) | **60.0** |
| Height (Y) | **60.0** |
| Depth (Z) | **60.0** |
| Wall thickness | 2.4 |
| Front wall | 2.4 |
| Rear cover | 2.4 |
| Vertical corner radius | 3.0 |
| Front/rear edge chamfer | 1.0 × 45° optional |
| Colour/material | PETG preferred; PLA acceptable |

The cube sits on four rubber feet. The front face is flat and vertical; there is no
tilt. The user sees a plain square face with the display in the upper-middle,
buttons at the four corners, and a subtle microphone grille above the display.

### 4.2 Front face

```
        +--------------------------------+
        |  (Vol+)                (Vol-)  |
        |             mic                |
        |          +----------+          |
        |          |  OLED    |          |
        |          +----------+          |
        |                                |
        |  (BOOT)                (RST)  |
        +--------------------------------+
```

| Feature | Position / size |
|---|---|
| OLED window | **22.2 W × 11.5 H**, centre at **x = 0, y = +5.1** |
| Window edge | 0.5 mm chamfer or small round; no sharp lip |
| Volume button holes | Ø4.8 at **x = ±9.5, y = +17.5** |
| BOOT/RST holes | Ø4.8 at **x = ±9.5, y = −17.5** |
| Button counterbores | Ø7.2 × 1.5 deep from the inside |
| Microphone ports | 3 × Ø1.8 at **y = +16.0, x = −3, 0, +3** |
| Front vents | Optional 2 × 8 × 1.2 slots above the display |

**Button caps:** four identical printed caps, inserted from inside. Cap top is
Ø4.4 × 3.2 long, the flange is Ø7.0 × 1.2, and the stem is Ø2.2 × 3.4. The cap
protrudes 0.8 mm in front of the face; the flange sits in the counterbore; the stem
reaches the tactile switch at Z ≈ 7.0.

The display window is the only large front opening. The OLED module is larger than
the window and is trapped behind the front wall; a foam pad behind the module
prevents it from rattling.

**Active-area alignment:** the module pocket centre is at **y = 0**, while the
window centre is at **y = +5.1**. This 5.1 mm offset accounts for the active area
being 3.0 mm below the module top. The pocket is 0.3–0.5 mm larger than the module
on each side.

### 4.3 Right side

```
        +----------------------+
        |                      |
        |    o o o o o         |
        |    o o o o o         |  speaker
        |    o o o o o         |  grille
        |    o o o o o         |
        |                      |
        +----------------------+
```

| Feature | Value |
|---|---|
| Speaker grille | 5 columns × 4 rows, Ø3.0, 6 mm pitch |
| Grille envelope | 26 W (Y) × 16 H (Z), centred at y = 0, z = 22 |
| Speaker bay | 12.6 deep (X) × 32 (Y) × 26 (Z) |
| Speaker bay X range | **15.0…27.6** |
| Speaker gasket | 1 mm foam tape or 2 mm foam ring |
| Cable notch | 4 × 8 mm in the bay wall, deburred |

The speaker is mounted from inside, facing +X. The right side is chosen because
the board’s JST connector is on the right edge and because the front bottom corners
must remain free for BOOT/RST. The bay starts at X = 15.0 so it does not collide
with the board rail.

### 4.4 Bottom

| Feature | Value |
|---|---|
| USB-C cable tunnel | 14 W × 10 H (Z = 8…16), through bottom wall |
| Cable exit | Bottom centre; use a right-angle USB-C cable or 8–10 mm feet |
| Feet | 4 recesses Ø10 × 1.5 deep at the corners; stick-on rubber feet |
| Vent slots | 2 × 3 × 12, optional |

The cable exits downward. Because the board’s USB-C is on the bottom edge, the
case needs either a right-angle cable or 8–10 mm rubber feet so the cable can pass
under the cube without tipping it.

### 4.5 Rear cover

- 60 × 60 × 2.4 mm outer plate.
- 54.8 × 54.8 × 8 mm inner plug; 0.2–0.3 mm clearance to the front shell.
- 4 cantilever snap tabs, one at each side midpoint.
- 4–6 ventilation slots, 3 × 12 mm, through plate + plug.
- 12 × 2 mm pry notch at the bottom centre.
- Optional small embossed logo or version mark; keep it < 0.6 mm deep.

---

## 5. Internal layout

Coordinate system: **X** right, **Y** up, **Z** from front face (0) to rear (60).
The front panel is at Z = 0.

| Part | Position |
|---|---|
| Main board | Centre (0, 0); PCB front at **Z = 12.0**; PCB back at **Z ≈ 13.6** |
| Board envelope | 26 W × 39 H × 10 deep; keep 1 mm clear around it |
| OLED module | Pocket centre (0, 0); pocket Z = **2.4…10.4** |
| OLED window | Centre (0, +5.1); through front wall |
| Button switches | Front side of board, approximately Z = 7; caps reach them |
| Speaker bay | X = **15.0…27.6**, Y = **−16…+16**, Z = **9…35** |
| Board rails | X = **±13.0 to ±14.3**, Y = **−20…+20**, Z = **12.0…14.5** |
| USB tunnel | X = **−7…+7**, Y = **−30…−19**, Z = **8…16** |
| Rear cover plug | Z = **49.6…57.6** |
| Rear plate | Z = **57.6…60.0** |

### 5.1 Board retention

- Two side rails, 1.3 mm wide × 2.5 mm deep, at the board’s left and right edges.
- Top and bottom ledges, split around the USB-C opening.
- The left rail needs a **12 mm notch** around the 8-pin I²C/UART header and its
  wires.
- The right rail needs a **10 mm notch** around the speaker JST connector.
- The board slides in from the rear before the cover is fitted.
- A 1 mm foam strip on the rear cover presses the board forward against the rails.
- No screws, no glue on the board.

### 5.2 Display retention

- Front window lip overlaps the module by ~1.0 mm on all sides.
- Pocket walls have 0.3–0.5 mm clearance.
- 1 mm foam tape on the pocket’s rear face.
- Optional two small anti-drop clips at the pocket top and bottom.
- The OLED header and wires exit the pocket toward the board’s left-edge header.

### 5.3 Speaker chamber

- The speaker sits in the right-side bay and faces the grille.
- The bay is open to the interior; a full sealed chamber is not required in v0.1.
- A foam gasket around the speaker face reduces buzz and leakage.
- The speaker cable routes through a 4 × 8 mm notch to the board’s JST.
- Keep at least 3 mm between the speaker magnet and the board.

### 5.4 Microphone

The XH-S3E-AI has an onboard MEMS microphone, but its exact position is not
confirmed in the public documentation. The v0.1 design puts a 3-hole grille above
the display at Y = +16, plus optional top vents.

Before final printing:

1. Photograph the board under bright light and locate the microphone port.
2. If it is not within ~4 mm of the front grille, move the grille or add an
   internal acoustic channel.
3. Keep the microphone at least 30 mm from the speaker grille if possible.
4. Test with the rear cover on; if the mic sounds muffled, enlarge the front port
   or add a side port near the board’s top edge.

---

## 6. Snap-fit rear cover

### 6.1 Tabs

- Four cantilever tabs, one at each side midpoint.
- Tab: 1.0 thick × 6.0 wide × 8.0 long, attached to the rear plate.
- Bump: Ø1.6 half-cylinder or 0.8 mm hemispherical protrusion, 3 mm long.
- Lead-in: 30–45° chamfer on the bump’s insertion side.
- Tab material: same PETG as the shell; do not use brittle PLA for the tabs if the
  case will be opened often.

### 6.2 Slots

- Matching slots in the front shell walls: 7.0 × 3.0 × 1.2 deep.
- Slot position: Z = 51.0…54.0, centred on each side midpoint.
- 0.25–0.3 mm clearance around the tab.
- Slots must not break through the outer wall.

### 6.3 Retention target

- Cover holds with light hand pressure.
- No rattle when the cube is tapped or the speaker plays.
- 10 open/close cycles without cracking or permanent deformation.
- Pry notch at the bottom allows removal with a fingernail or plastic spudger.

---

## 7. Tolerances and print settings

### 7.1 Fit clearances

| Interface | Clearance |
|---|---:|
| Board to rails | 0.3 per side |
| OLED module to pocket | 0.3 per side |
| Speaker to bay | 0.4 per side |
| Rear plug to front shell | 0.25 per side |
| Snap tab to slot | 0.25–0.3 |
| Button cap to hole | 0.2 radial |
| Button cap stem to switch | 0.3 axial preload |

### 7.2 Recommended print

| Setting | Value |
|---|---|
| Nozzle | 0.4 mm |
| Layer height | 0.2 mm |
| Walls/perimeters | 3 |
| Top/bottom layers | 4 |
| Infill | 15–20%, gyroid or cubic |
| Material | PETG preferred; PLA acceptable for a closed indoor unit |
| Supports | None |
| Front shell orientation | Front face down |
| Rear cover orientation | Outside face down |
| Button caps | Domed/top face down |
| Bed adhesion | Brim optional for PETG |

### 7.3 Design rules

- Minimum wall: 1.2 mm; structural walls 2.4 mm.
- Minimum hole: 1.2 mm; microphone holes 1.8 mm.
- No unsupported bridges longer than 8 mm.
- Chamfer the OLED window and USB tunnel edges by 0.5–1.0 mm.
- Keep snap tabs vertical in the print orientation.
- Avoid sharp internal corners near the snap slots.

---

## 8. Assembly sequence

1. Print the front shell, rear cover, and four button caps.
2. Clean the OLED window and test-fit the OLED module without electronics.
3. Solder or connect the OLED’s 4 wires; insert the module into the pocket.
4. Apply 1 mm foam tape behind the OLED; route the wires to the board header.
5. Insert the four button caps from inside; check that each moves freely.
6. Slide the board into the rails; connect the OLED and speaker.
7. Place the speaker in the right bay with a foam gasket; route its cable.
8. Add foam to the rear cover where it presses the board.
9. Snap the rear cover on; check all buttons and the USB-C cable.
10. Fit four rubber feet and test on a desk.

No glue is required. Foam tape is the only consumable besides the feet.

---

## 9. Bill of materials

| Item | Qty | Notes |
|---|---:|---|
| Front shell print | 1 | PETG, front down |
| Rear cover print | 1 | PETG, outside down |
| Button caps | 4 | Same material |
| Rubber feet | 4 | Ø8–10 mm, 2–5 mm thick |
| Foam tape | As needed | 1 mm, behind OLED and board |
| Speaker gasket foam | 1 | 1–2 mm ring |
| Right-angle USB-C cable | 1 | Or use 8–10 mm feet with a straight cable |
| OLED module | 1 | 24.7 × 27 mm, 0.96″ |
| Speaker | 1 | 20 × 30 × 10 mm nominal |
| XH-S3E-AI board | 1 | 39 × 26 mm |

---

## 10. Validation plan

### 10.1 Fit coupon (print before the full case)

Print a small coupon containing:

- A 30 mm section of the board rail.
- One corner of the OLED pocket with the window lip.
- One snap tab and slot.
- One button hole with counterbore and cap.

Check:

- Board slides in without forcing; no more than 0.5 mm lateral play.
- OLED active area is fully visible and centred in the window.
- Button cap presses the switch and returns freely.
- Snap tab clicks in and releases without cracking.

### 10.2 Full-case checks

- [ ] Overall dimensions 60 × 60 × 60 mm ±0.5.
- [ ] Front face is flat and the cube sits without wobble.
- [ ] OLED active area is not clipped by the bezel.
- [ ] All four buttons actuate with a firm click.
- [ ] USB-C cable inserts fully; no strain on the board.
- [ ] Speaker grille is open; no buzz or rattle at normal volume.
- [ ] Microphone works from 1 m in a normal voice with the cover on.
- [ ] Rear cover holds securely; 10 open/close cycles pass.
- [ ] Board does not move or rattle when the cube is shaken gently.
- [ ] No supports were required; no severe warping.
- [ ] 1-hour playback thermal check: case is comfortable to touch.

---

## 11. Risks and open questions

| Risk / question | Impact | Mitigation |
|---|---|---|
| OLED active area is centred, not 3 mm from top | Display sits low in the window | Measure the module; adjust window Y |
| OLED module is 11 mm deep with header | Pocket/board collision | Increase pocket depth; move board back |
| Speaker is larger or round | Does not fit right bay | Measure; resize bay and grille |
| Board button centres differ from ±9.5/±17.5 | Caps miss switches | Measure; update hole positions |
| Microphone is under the OLED module | Muffled voice input | Locate mic; add front/side port or channel |
| Snap tabs too stiff or too loose | Hard to open or rattles | Print fit coupon; tune bump 0.6–0.9 mm |
| USB-C cable lifts the cube | Unstable on desk | Right-angle cable or 8–10 mm feet |
| PLA tabs crack after repeated opening | Cover fails | Use PETG for the rear cover |

**Decisions still open:**

1. Confirm the 60 mm cube size versus a 55 mm cube.
2. Confirm the speaker stays on the right side (recommended) or moves to the front.
3. Confirm the OLED active-area offset and module depth with calipers.
4. Confirm the four button centres and the microphone location.
5. Confirm the actual speaker dimensions.

---

## 12. CAD parameter table

These are the values a parametric model should expose:

| Parameter | Value |
|---|---:|
| `case_w`, `case_h`, `case_d` | 60, 60, 60 |
| `wall` | 2.4 |
| `corner_radius` | 3.0 |
| `board_w`, `board_h`, `board_t` | 26, 39, 1.6 |
| `board_front_z` | 12.0 |
| `oled_w`, `oled_h`, `oled_d` | 24.7, 27.0, 8.0 |
| `oled_active_w`, `oled_active_h` | 21.74, 10.86 |
| `oled_active_top_offset` | 3.0 |
| `window_w`, `window_h` | 22.2, 11.5 |
| `window_center_y` | 5.1 |
| `button_x`, `button_y` | 9.5, 17.5 |
| `button_hole` | 4.8 |
| `button_counterbore` | 7.2 × 1.5 |
| `speaker_w`, `speaker_h`, `speaker_d` | 30, 20, 10 |
| `speaker_bay_x` | 15.0…27.6 |
| `speaker_bay_y` | −16…+16 |
| `speaker_bay_z` | 9…35 |
| `snap_tab_t`, `snap_tab_w`, `snap_tab_l` | 1.0, 6.0, 8.0 |
| `snap_bump` | 0.8 |
| `snap_slot_depth` | 1.2 |
| `fit_clearance` | 0.3 |

---

## 13. Revision history

| Rev | Date | Change |
|---|---|---|
| 0.1 | 2026-12-01 | Initial specification; no CAD yet |
