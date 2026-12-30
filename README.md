# Idle Brake Lights

A PengVIn mod for the title that keeps your brake lights on while stopped with the engine running, including on attached trailers.

## Behavior

- Driver's seat only; pauses when you exit, switch off the engine, or turn the mod off.
- Takes over from the title's brake lights below `3.0 m/s` while braking so they never blink off before stopping.
- Keeps brake lights solidly lit while holding the handbrake and revving at a stop (no flicker on throttle release).
- Releases immediately when pulling away forward or reversing (using live vehicle control inputs so holding brake continuously into reverse cuts off cleanly too).
- Mirrors the same hold and release onto any directly attached trailer.

## Settings

Configured in **Pause → Settings → PengVIn → Mods → Idle Brake Lights**:

- **Enabled** *(on)* — master switch.
- **Only when headlights are on** *(off)* — keeps idle brake lights off while both low and high beams are off.

## Install

1. Extract the archive into your PengVIn mods folder (`~/.local/share/PengVIn/mods/` by default) so you have `mods/idle-brake-lights/mod.toml`.
2. In PengVIn Launcher, open **Mods**, refresh, and enable **Idle Brake Lights**.
3. Start the title.

Logs are written to `.pengvin/logs/idle-brake-lights.log`.

## Build and test

```sh
cargo fmt --check
cargo clippy --release --locked -- -D warnings
cargo build --release --locked
cargo test --release --locked
cc -Ivendor/pengvin-mod/include tests/host.c -o target/host -ldl
target/host target/release/libidle_brake_lights.so
```

Made for title build `1.0.2.1`, single-player. Mods that also override brake lights on layer 2 (such as `brake-check`) conflict in low-speed flash windows below `3.0 m/s` (`10.8 km/h`).

## Licence

MIT, see [LICENSE](LICENSE).
