//! Keeps brake lights on for the player's vehicle and any attached trailer while stopped with the
//! engine running. The game keeps full control at all other times.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, PoisonError};

use pengvin_mod::{Host, LogLevel, NativeMod, declare_mod};

type Handle = [u64; 2];

const PLAYER_PED_ID: u64 = 0x6471_F11F_F69D_8A77;
const GET_VEHICLE_PED_IS_USING: u64 = 0xE5D1_5782_9F6B_52FE;
const GET_PED_IN_VEHICLE_SEAT: u64 = 0x8F49_AC99_44BF_22DD;
const GET_ENTITY_SPEED: u64 = 0x5ACC_207E_0494_5AEF;
const DOES_ENTITY_EXIST: u64 = 0xD1F0_E988_2BD4_2914;
const GET_IS_VEHICLE_ENGINE_RUNNING: u64 = 0xD336_13CF_E552_CF8A;
const SET_LIGHTS_STATE: u64 = 0x322D_BCF7_D628_E999;
const SET_LIGHTS_TO_CONTROL_INPUT_STATE: u64 = 0xE4DD_7ADC_A161_102B;
const GET_LIGHTS_STATE: u64 = 0x67AB_7A08_3869_3A63;
const IS_CONTROL_PRESSED: u64 = 0x6A8D_A5B5_0C5D_E432;
const GET_CONTROL_NORMAL: u64 = 0xACD8_4A9C_13C3_6472;

// Optional natives: if absent on a build, the mod falls back cleanly instead of disabling itself.
const GET_VEHICLE_TRAILER_VEHICLE: u64 = 0x613C_F8BE_3079_85DC;
const TRY_GET_VEHICLE_CONTROL_INPUT_VALUE: u64 = 0x2FB1_02F5_2A8C_C950;
/// Whether something holds a light group; `_GET_LIGHTS_STATE` only says whether the group is lit.
const GET_LIGHTS_FLAG: u64 = 0x4D64_9D5A_69C1_BD17;

const REQUIRED_NATIVES: [(&str, u64); 11] = [
    ("PLAYER_PED_ID", PLAYER_PED_ID),
    ("GET_VEHICLE_PED_IS_USING", GET_VEHICLE_PED_IS_USING),
    ("GET_PED_IN_VEHICLE_SEAT", GET_PED_IN_VEHICLE_SEAT),
    ("GET_ENTITY_SPEED", GET_ENTITY_SPEED),
    ("DOES_ENTITY_EXIST", DOES_ENTITY_EXIST),
    (
        "GET_IS_VEHICLE_ENGINE_RUNNING",
        GET_IS_VEHICLE_ENGINE_RUNNING,
    ),
    ("_SET_LIGHTS_STATE", SET_LIGHTS_STATE),
    (
        "_SET_LIGHTS_TO_CONTROL_INPUT_STATE",
        SET_LIGHTS_TO_CONTROL_INPUT_STATE,
    ),
    ("_GET_LIGHTS_STATE", GET_LIGHTS_STATE),
    ("IS_CONTROL_PRESSED", IS_CONTROL_PRESSED),
    ("GET_CONTROL_NORMAL", GET_CONTROL_NORMAL),
];

/// Control hashes: brake, handbrake, and throttle (which brakes while rolling backward).
const PEDALS: [u64; 3] = [0x6E1F_639B, 0x65D2_4C98, 0x5B9F_D4E2];
const BRAKE: u8 = 1;
const HANDBRAKE: u8 = 2;
const THROTTLE: u8 = 4;
const PEDAL_TOUCHED: f32 = 0.1;

/// Vehicle control input keys for `TRY_GET_VEHICLE_CONTROL_INPUT_VALUE`.
const INPUT_THROTTLE: u64 = 0xEA01_51DC;
const INPUT_BRAKE: u64 = 0x0E83_633C;

/// Light group hashes for `_GET_LIGHTS_STATE` / `_SET_LIGHTS_STATE`.
const BRAKE_LIGHTS: u64 = 0x6D5B_C0DC;
const LOW_BEAMS: u64 = 0xC6A2_C4F2;
const HIGH_BEAMS: u64 = 0xE3A0_BAC9;

const OVERRIDE_LAYER: u64 = 2;
const DRIVER_SEAT: u64 = 0xFFFF_FFFF; // -1 as i32

/// Metres per second. The gap between the two stops flicker while settling on springs.
const STOPPED_BELOW: f32 = 0.3;
const MOVING_ABOVE: f32 = 0.8;
const SETTLES_WITHIN: f32 = 0.4;
/// Take over below this speed while the game's own brake lights are still lit so they never blink off.
const TAKE_OVER_BELOW: f32 = 3.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Hold {
    #[default]
    Off,
    /// Slowing down; tracks pedals pressed at takeover.
    Braking(u8),
    /// Stopped (or settling for `rolling` s). Flags: `(brake_carried_in, reached_zero)`.
    Stopped(f32, bool, bool),
    /// Released for reverse; stays released while `BRAKE` remains held.
    Reversing,
}

#[derive(Clone, Copy)]
struct Reading {
    dt: f32,
    engine_running: bool,
    speed: f32,
    pedals: u8,
    game_lit: bool,
    input_reversing: bool,
}

impl Hold {
    fn is_held(self) -> bool {
        matches!(self, Self::Braking(_) | Self::Stopped(_, _, _))
    }

    /// A NaN speed compares false everywhere and counts as moving.
    fn next(self, now: Reading) -> Self {
        let Reading {
            dt,
            engine_running,
            speed,
            pedals,
            game_lit,
            input_reversing,
        } = now;
        if !engine_running {
            return Self::Off;
        }
        let driving_off = pedals & THROTTLE != 0 && pedals & (BRAKE | HANDBRAKE) == 0;
        let reversing_off = pedals & BRAKE != 0 && pedals & (THROTTLE | HANDBRAKE) == 0;
        let brake_carried_in = match self {
            Self::Stopped(_, carried, _) => carried && pedals & BRAKE != 0,
            Self::Off | Self::Braking(_) | Self::Reversing => pedals & BRAKE != 0,
        };
        let reached_zero = match self {
            Self::Stopped(_, _, zero) => zero || speed == 0.0,
            Self::Off | Self::Braking(_) | Self::Reversing => speed == 0.0,
        };

        if speed < STOPPED_BELOW {
            let fresh_reverse =
                matches!(self, Self::Stopped(_, false, _) | Self::Reversing) && reversing_off;
            let moving_from_zero =
                matches!(self, Self::Stopped(_, true, true)) && reversing_off && speed > 0.0;
            let live_reverse = matches!(self, Self::Stopped(_, _, _) | Self::Reversing)
                && input_reversing
                && pedals & (THROTTLE | HANDBRAKE) == 0;
            return if fresh_reverse || moving_from_zero || live_reverse {
                Self::Reversing
            } else if driving_off {
                Self::Off
            } else {
                Self::Stopped(0.0, brake_carried_in, reached_zero)
            };
        }

        if let Self::Stopped(rolling, _, _) = self {
            let rolling = rolling + dt;
            let settling = speed < MOVING_ABOVE && rolling < SETTLES_WITHIN;
            return if settling && !driving_off && !reversing_off {
                Self::Stopped(rolling, brake_carried_in, false)
            } else {
                Self::Off
            };
        }

        let still_braking = match self {
            // Never the throttle: it only brakes when rolling backward, and then drives off.
            Self::Off if game_lit => pedals & !THROTTLE,
            Self::Off | Self::Stopped(_, _, _) | Self::Reversing => 0,
            Self::Braking(at_takeover) => at_takeover & pedals,
        };
        if speed < TAKE_OVER_BELOW && still_braking != 0 {
            Self::Braking(still_braking)
        } else {
            Self::Off
        }
    }
}

struct Car {
    vehicle: Handle,
    trailer: Option<Handle>,
    hold: Hold,
    seen_dark: bool,
}

#[derive(Default)]
struct State {
    car: Option<Car>,
    checked: bool,
    usable: bool,
    trailers: bool,
    live_inputs: bool,
}

struct Settings {
    enabled: AtomicU32,
    headlights_only: AtomicU32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: AtomicU32::new(0),
            headlights_only: AtomicU32::new(0),
        }
    }
}

struct IdleBrakeLights {
    host: Host,
    settings: Settings,
    state: Mutex<State>,
}

impl IdleBrakeLights {
    fn call<const N: usize>(&self, native: u64, args: &[u64]) -> Option<[u64; N]> {
        // SAFETY: called only on the script thread with matching argument cells.
        unsafe { self.host.natives().call::<N>(native, args) }
    }

    fn handle(&self, native: u64, args: &[u64]) -> Option<Handle> {
        self.call::<2>(native, args).filter(|h| *h != [0, 0])
    }

    fn flag(&self, native: u64, args: &[u64]) -> bool {
        self.call::<1>(native, args)
            .is_some_and(|r| r[0] & 0xFF != 0)
    }

    fn driven_vehicle(&self) -> Option<Handle> {
        let ped = self.handle(PLAYER_PED_ID, &[])?;
        let vehicle = self.handle(GET_VEHICLE_PED_IS_USING, &[ped[0], ped[1], 0])?;
        let driver = self.handle(
            GET_PED_IN_VEHICLE_SEAT,
            &[vehicle[0], vehicle[1], DRIVER_SEAT],
        )?;
        (driver == ped).then_some(vehicle)
    }

    fn headlights_on(&self, vehicle: Handle) -> bool {
        self.flag(GET_LIGHTS_STATE, &[vehicle[0], vehicle[1], LOW_BEAMS])
            || self.flag(GET_LIGHTS_STATE, &[vehicle[0], vehicle[1], HIGH_BEAMS])
    }

    fn attached_trailer(&self, vehicle: Handle) -> Option<Handle> {
        let mut trailer: Handle = [0, 0];
        let args = [vehicle[0], vehicle[1], (&raw mut trailer) as u64];
        if self.flag(GET_VEHICLE_TRAILER_VEHICLE, &args)
            && trailer != [0, 0]
            && trailer != vehicle
            && self.flag(DOES_ENTITY_EXIST, &trailer)
        {
            Some(trailer)
        } else {
            None
        }
    }

    fn control_input(&self, vehicle: Handle, key: u64) -> Option<f32> {
        let mut value: f32 = 0.0;
        let args = [vehicle[0], vehicle[1], key, (&raw mut value) as u64];
        self.flag(TRY_GET_VEHICLE_CONTROL_INPUT_VALUE, &args)
            .then_some(value)
    }

    fn pedal_down(&self, control: u64) -> bool {
        let args = [0, control];
        self.flag(IS_CONTROL_PRESSED, &args)
            || self
                .call::<1>(GET_CONTROL_NORMAL, &args)
                .is_some_and(|r| f32::from_bits(r[0] as u32) > PEDAL_TOUCHED)
    }

    fn update(
        &self,
        car: &mut Car,
        dt: f32,
        trailers: bool,
        live_inputs: bool,
        headlights_only: bool,
    ) {
        let vehicle = car.vehicle;
        let Some(raw_speed) = self.call::<1>(GET_ENTITY_SPEED, &vehicle) else {
            return;
        };
        let speed = f32::from_bits(raw_speed[0] as u32);
        let engine_running = self.flag(GET_IS_VEHICLE_ENGINE_RUNNING, &vehicle);
        let was = car.hold;

        if !engine_running || (headlights_only && !self.headlights_on(vehicle)) {
            car.hold = Hold::Off;
            car.seen_dark = true;
            if was.is_held() {
                self.release_car(car);
            }
            return;
        }

        let lit = self.flag(GET_LIGHTS_STATE, &[vehicle[0], vehicle[1], BRAKE_LIGHTS]);
        car.seen_dark |= !was.is_held() && !lit;

        let mut pedals = 0;
        if speed < TAKE_OVER_BELOW || was.is_held() {
            for (bit, control) in PEDALS.iter().enumerate() {
                pedals |= u8::from(self.pedal_down(*control)) << bit;
            }
        }

        let input_reversing = live_inputs
            && speed < STOPPED_BELOW
            && matches!(was, Hold::Stopped(_, _, _) | Hold::Reversing)
            && self
                .control_input(vehicle, INPUT_THROTTLE)
                .zip(self.control_input(vehicle, INPUT_BRAKE))
                .is_some_and(|(throttle, brake)| {
                    throttle < -PEDAL_TOUCHED && brake <= PEDAL_TOUCHED
                });

        car.hold = was.next(Reading {
            dt,
            engine_running,
            speed,
            pedals,
            game_lit: lit && car.seen_dark,
            input_reversing,
        });

        if car.hold.is_held() {
            let new_trailer = if trailers {
                self.attached_trailer(vehicle)
            } else {
                None
            };
            if car.trailer != new_trailer {
                if let Some(old) = car.trailer
                    && was.is_held()
                {
                    self.release(old);
                }
                car.trailer = new_trailer;
            }
            self.hold(vehicle);
            if let Some(trailer) = car.trailer {
                self.hold(trailer);
            }
            car.seen_dark = false;
        } else if was.is_held() {
            self.release_car(car);
        }
    }

    /// Holds the brake lights on unless something already holds them: this mod, or another one
    /// flashing them. Once that one lets go, the next tick takes over.
    fn hold(&self, vehicle: Handle) {
        if !self.flag(GET_LIGHTS_FLAG, &[vehicle[0], vehicle[1], BRAKE_LIGHTS]) {
            self.set_brake_lights(SET_LIGHTS_STATE, vehicle, true);
        }
    }

    fn release_car(&self, car: &mut Car) {
        self.release(car.vehicle);
        if let Some(trailer) = car.trailer.take() {
            self.release(trailer);
        }
    }

    fn release(&self, vehicle: Handle) {
        if self.flag(DOES_ENTITY_EXIST, &vehicle) {
            self.set_brake_lights(SET_LIGHTS_TO_CONTROL_INPUT_STATE, vehicle, false);
        }
    }

    fn set_brake_lights(&self, native: u64, vehicle: Handle, on: bool) {
        let args = [
            vehicle[0],
            vehicle[1],
            BRAKE_LIGHTS,
            u64::from(on),
            OVERRIDE_LAYER,
            0,
        ];
        // SAFETY: as in `call`.
        unsafe { self.host.natives().call_void(native, &args) };
    }

    fn check_natives(&self, state: &mut State) {
        let natives = self.host.natives();
        let missing: Vec<&str> = REQUIRED_NATIVES
            .iter()
            .filter(|(_, hash)| !natives.exists(*hash))
            .map(|(name, _)| *name)
            .collect();
        if !missing.is_empty() {
            self.host.log(
                LogLevel::Error,
                &format!("inactive: missing {}", missing.join(", ")),
            );
            state.usable = false;
            return;
        }
        state.usable = true;
        state.trailers = natives.exists(GET_VEHICLE_TRAILER_VEHICLE);
        state.live_inputs = natives.exists(TRY_GET_VEHICLE_CONTROL_INPUT_VALUE);
        if !state.trailers {
            self.host.log(
                LogLevel::Warn,
                "trailer support inactive: native unavailable",
            );
        }
        if !state.live_inputs {
            self.host.log(
                LogLevel::Warn,
                "live reverse input inactive: native unavailable",
            );
        }
        if !natives.exists(GET_LIGHTS_FLAG) {
            self.host.log(
                LogLevel::Warn,
                "shared-hold check inactive: _GET_LIGHTS_FLAG unavailable",
            );
        }
    }
}

impl NativeMod for IdleBrakeLights {
    fn init(host: Host) -> Result<Self, String> {
        Ok(Self {
            host,
            settings: Settings::default(),
            state: Mutex::default(),
        })
    }

    fn register(&self, host: Host) -> Result<(), String> {
        let config = host.config();
        let enabled = config
            .register_bool(
                "enabled",
                "Enabled",
                "Master switch for keeping brake lights on while stopped with the engine running.",
                true,
                None,
                0,
            )
            .ok_or("failed to register enabled setting")?;
        let headlights_only = config
            .register_bool(
                "headlights_only",
                "Only when headlights are on",
                "Keep idle brake lights off while both low and high beams are off.",
                false,
                None,
                0,
            )
            .ok_or("failed to register headlights_only setting")?;

        self.settings.enabled.store(enabled, Ordering::Relaxed);
        self.settings
            .headlights_only
            .store(headlights_only, Ordering::Relaxed);

        host.log(
            LogLevel::Info,
            concat!("Idle Brake Lights ", env!("CARGO_PKG_VERSION"), " loaded"),
        );
        Ok(())
    }

    fn tick(&self, _frame: u32, dt: f64, player_ready: bool) {
        if !player_ready {
            return;
        }
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if !state.checked {
            state.checked = true;
            self.check_natives(&mut state);
        }
        if !state.usable {
            return;
        }

        let config = self.host.config();
        let enabled = config.get_bool(self.settings.enabled.load(Ordering::Relaxed));
        let vehicle = if enabled { self.driven_vehicle() } else { None };
        if state.car.as_ref().map(|car| car.vehicle) != vehicle {
            if let Some(mut old) = state.car.take()
                && old.hold.is_held()
            {
                self.release_car(&mut old);
            }
            state.car = vehicle.map(|vehicle| Car {
                vehicle,
                trailer: None,
                hold: Hold::Off,
                seen_dark: true,
            });
        }

        let headlights_only =
            config.get_bool(self.settings.headlights_only.load(Ordering::Relaxed));
        let (trailers, live_inputs) = (state.trailers, state.live_inputs);
        if let Some(car) = &mut state.car {
            self.update(car, dt as f32, trailers, live_inputs, headlights_only);
        }
    }
}

declare_mod!(IdleBrakeLights);

#[cfg(test)]
mod tests {
    use super::*;

    const STILL: Hold = Hold::Stopped(0.0, false, true);

    fn at(speed: f32, pedals: u8, game_lit: bool) -> Reading {
        Reading {
            dt: 0.1,
            engine_running: true,
            speed,
            pedals,
            game_lit,
            input_reversing: false,
        }
    }

    #[test]
    fn stopped_needs_engine_and_avoids_flicker() {
        assert_eq!(Hold::Off.next(at(0.0, 0, false)), STILL);
        assert_eq!(Hold::Off.next(at(0.5, 0, false)), Hold::Off);
        assert_eq!(
            STILL.next(at(0.5, 0, false)),
            Hold::Stopped(0.1, false, false)
        );
        assert_eq!(STILL.next(at(0.9, 0, true)), Hold::Off);
        assert_eq!(STILL.next(at(f32::NAN, BRAKE, true)), Hold::Off);
        assert_eq!(
            STILL.next(Reading {
                engine_running: false,
                ..at(0.0, BRAKE, true)
            }),
            Hold::Off
        );
    }

    #[test]
    fn forward_and_reverse_release_immediately() {
        assert_eq!(STILL.next(at(0.0, THROTTLE, false)), Hold::Off);
        assert_eq!(STILL.next(at(0.5, THROTTLE, false)), Hold::Off);
        assert_eq!(STILL.next(at(0.0, THROTTLE | BRAKE, false)), STILL);
        assert_eq!(
            Hold::Stopped(0.35, false, false).next(at(0.5, 0, false)),
            Hold::Off
        );
        assert_eq!(
            Hold::Stopped(0.35, false, false).next(at(0.1, 0, false)),
            Hold::Stopped(0.0, false, false)
        );
        assert_eq!(STILL.next(at(0.0, BRAKE, false)), Hold::Reversing);
        assert_eq!(Hold::Reversing.next(at(0.1, BRAKE, false)), Hold::Reversing);
        assert_eq!(Hold::Reversing.next(at(0.4, BRAKE, false)), Hold::Off);
        assert_eq!(Hold::Reversing.next(at(0.0, 0, false)), STILL);
        let rev_input = Reading {
            input_reversing: true,
            ..at(0.0, BRAKE, false)
        };
        assert_eq!(
            Hold::Stopped(0.0, true, true).next(rev_input),
            Hold::Reversing
        );
    }

    #[test]
    fn braking_takeover_keeps_lights_lit_until_stopped() {
        assert_eq!(Hold::Off.next(at(2.0, BRAKE, false)), Hold::Off);
        assert_eq!(Hold::Off.next(at(9.0, BRAKE, true)), Hold::Off);
        let held = Hold::Off.next(at(2.0, BRAKE, true));
        assert_eq!(held, Hold::Braking(BRAKE));
        assert_eq!(held.next(at(1.0, BRAKE, false)), held);
        assert_eq!(held.next(at(1.0, 0, true)), Hold::Off);
        assert_eq!(
            held.next(at(0.2, BRAKE, false)),
            Hold::Stopped(0.0, true, false)
        );
        assert_eq!(
            Hold::Stopped(0.0, true, false).next(at(0.1, BRAKE, false)),
            Hold::Stopped(0.0, true, false)
        );
        assert_eq!(
            held.next(at(0.0, BRAKE, false)),
            Hold::Stopped(0.0, true, true)
        );
        assert_eq!(
            Hold::Stopped(0.0, true, true).next(at(0.01, BRAKE, false)),
            Hold::Reversing
        );
    }

    #[test]
    fn throttle_never_takes_over() {
        let held = Hold::Off.next(at(2.0, BRAKE | THROTTLE, true));
        assert_eq!(held, Hold::Braking(BRAKE));
        assert_eq!(held.next(at(2.0, THROTTLE, true)), Hold::Off);
        assert_eq!(Hold::Off.next(at(2.0, THROTTLE, true)), Hold::Off);
    }

    #[test]
    fn handbrake_keeps_lights_lit_while_revving() {
        let rev_with_hb = at(0.0, HANDBRAKE | THROTTLE, false);
        assert_eq!(STILL.next(rev_with_hb), STILL);
        assert_eq!(STILL.next(at(0.0, HANDBRAKE, false)), STILL);
        assert_eq!(STILL.next(at(0.0, THROTTLE, false)), Hold::Off);

        let rev_in_with_hb = Reading {
            input_reversing: true,
            ..at(0.0, HANDBRAKE | BRAKE, false)
        };
        assert_eq!(STILL.next(rev_in_with_hb), STILL);
        assert_eq!(STILL.next(at(0.0, BRAKE, false)), Hold::Reversing);
        assert_eq!(STILL.next(at(0.9, HANDBRAKE | THROTTLE, false)), Hold::Off);
    }
}
