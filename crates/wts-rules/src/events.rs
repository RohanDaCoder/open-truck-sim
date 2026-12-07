//! What the rules say happened. The economy lane books `Money`; the HUD lane shows `Message` text.

/// Why money left the account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoneyReason {
    Fine(crate::fines::OffenceKind),
    Fuel,
    Repair,
}

#[derive(Clone, Debug, PartialEq)]
pub enum RulesEvent {
    /// Money out of the account, in the game's currency units (positive = the player pays).
    Money { reason: MoneyReason, amount: i64 },
    /// An offence was recorded: the message token from `police_data.sii` (`@@offence_speeding@@...`) and the amount.
    Offence { kind: crate::fines::OffenceKind, message: String, amount: i64 },
    /// The tank ran out.
    OutOfFuel,
    /// Fatigue warning: minutes left before the mandatory break (0 = break now).
    FatigueWarning { minutes_left: f32 },
    /// Sleep started or ended.
    SleepStarted,
    SleepEnded { game_minutes_slept: f32 },
    /// Damage added by a hit this frame, as fractions 0..1 of each part.
    Hit { truck: f32, trailer: f32, cargo: f32 },
}
