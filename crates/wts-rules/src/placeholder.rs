//! Stock rules no spec has described yet. Each item here is named `PLACEHOLDER_*` or lives in this
//! file, has a line in `run/lanes/re-questions.md` (lane `c1-rules`), and carries no fitted number:
//! it is either "not simulated" (None, 0) or the plain form the data file's own comment gives.
//! When `A:/dev/wts-re/specs/rules.md` answers one, replace it and delete the line here.

/// Q2: price of a liter at a station. `None` = unknown; refuelling then books nothing.
pub fn station_price_per_liter() -> Option<f32> {
    None
}

/// Q3: impact speed (m/s) under which a hit does no damage and is no crash offence.
pub const PLACEHOLDER_HIT_THRESHOLD_MPS: f32 = 0.0;

/// Q4: the weight modifier of "impact speed squared modified by weights" (`damage_data.sii`
/// comment on `truck_damage_coef`). 1.0 = unmodified.
pub const PLACEHOLDER_HIT_WEIGHT_MODIFIER: f32 = 1.0;

/// Q8: game minutes before the break at which the fatigue warnings show (besides 0).
pub const PLACEHOLDER_FATIGUE_WARN_MINUTES: &[f32] = &[];

/// Q9: speed (m/s) under which the truck counts as not driving for fatigue.
pub const PLACEHOLDER_DRIVING_SPEED_MPS: f32 = 0.0;

/// Q10: fraction of the driven time sleep takes away (1.0 = all of it).
pub const PLACEHOLDER_SLEEP_RECOVERY: f32 = 1.0;
