# ADR-006: microWakeWord for the custom phrase "Hey, real quick"

**Status:** Provisional — "Hey, real quick" training pending

## Context

The user wants a custom wake word. There is no on-device engine that accepts an arbitrary phrase at runtime; a wake-word model is a small classifier trained for one phrase. The current firmware ships the stock `wn9_alexa` model. Options are stock WakeNet (fixed phrases), Espressif custom WakeNet (paid), microWakeWord (open, train once), Porcupine (commercial generator), or PC-side streaming ASR (heavy).

The user chose **"Hey, real quick"** as the first iteration. The comma is orthographic; the model sees the phoneme sequence "hey real quick" (three syllables, three words). It meets the 3–4 syllable guidance better than a two-syllable phrase, but it is still a common conversational phrase, so false accepts are the main risk. Most of the household does not speak English; an English phrase does not by itself prevent other people from triggering it.

## Decision

Use **microWakeWord** for "Hey, real quick", with the stock WakeNet model as the fallback and push-to-talk on the BOOT button as the last resort. Train with hard negatives containing "hey real quick" in conversation, music, and speech, and with positive samples at several speaking rates, including the casual run-together pronunciation. Measure false accepts per hour before freezing the phrase. If FAR exceeds 1/hour with headphones, retrain a longer phrase such as "Hey, real quick, maestro" or "Okay studio".

## Consequences

- One-time training and TFLite Micro integration work.
- The model runs locally on the ESP32-S3; no continuous PC audio streaming.
- Performance depends on the phrase; measure false accepts/hour and false rejects at 0.5/1.5/3 m.
- Changing the phrase requires retraining, but not a firmware/protocol change.
- If integration stalls, the system still works with a stock word or PTT.
- If other household members trigger it, a distinctive non-English name or a second-stage confirmation is the mitigation.

## Alternatives

- **Stock WakeNet:** zero training, fixed phrase (Alexa/Jarvis/etc.).
- **Espressif custom WakeNet:** least integration, paid/partner service.
- **Porcupine:** closest to "any word" via a commercial generator; ESP32-S3 support and licensing must be verified.
- **PC-side openWakeWord:** easy to iterate, but streams audio continuously and defeats the low-power terminal design.
