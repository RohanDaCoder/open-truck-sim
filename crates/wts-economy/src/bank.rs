//! Bank: balance, history, loans (spec `economy.md` section 5) and the money events of the rules lane.

use crate::defs::{EconomyDefs, LoanOffer};
use wts_rules::{MoneyReason, RulesEvent};

/// Game minutes in a day.
pub const DAY_MIN: u32 = 1440;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    JobPay,
    LoanTaken,
    /// One line for all loans of the day (`@@bank_msg_payment@@`).
    LoanPayment,
    Rules(MoneyReason),
}

/// One bank history line; `amount` is signed (negative = money out).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub game_min: u32,
    pub amount: i64,
    pub reason: Reason,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Loan {
    pub principal: i64,
    pub interest_rate: f32,
    pub weeks: u32,
    /// Principal still owed (`B`).
    pub remaining: i64,
    /// Game minute the loan was taken; never changes (spec 7.5).
    pub time_stamp: u32,
}

impl Loan {
    pub fn new(offer: &LoanOffer, now_min: u32) -> Self {
        Loan {
            principal: offer.amount,
            interest_rate: offer.interest_rate,
            weeks: offer.duration_weeks,
            remaining: offer.amount,
            time_stamp: now_min,
        }
    }

    /// A loan read from a save (spec 7.6).
    pub fn from_saved(l: &crate::save::SavedLoan) -> Self {
        Loan {
            principal: l.original_amount,
            interest_rate: l.interest_rate,
            weeks: l.duration_weeks,
            remaining: l.amount,
            time_stamp: l.time_stamp,
        }
    }

    fn principal_week(&self) -> f32 {
        (self.principal as f32 / self.weeks.max(1) as f32).round()
    }

    /// Weekly annuity `W`.
    pub fn weekly(&self) -> i64 {
        let a = self.principal as f32;
        if self.interest_rate <= 0.001 {
            return self.principal_week() as i64;
        }
        let r = self.interest_rate / 52.0;
        let g = (1.0 + r).powi(self.weeks as i32);
        (a * r * g / (g - 1.0)).ceil() as i64
    }

    /// Daily charge `Q`.
    pub fn daily(&self) -> i64 {
        (self.weekly() as f32 / 7.0).ceil() as i64
    }

    /// Daily principal `Qp`.
    pub fn daily_principal(&self) -> i64 {
        (self.principal_week() / 7.0).ceil() as i64
    }

    /// One day's payment; `None` once the loan is paid off.
    fn pay_day(&mut self) -> Option<i64> {
        if self.remaining <= 0 {
            return None;
        }
        let (q, qp) = (self.daily(), self.daily_principal());
        if qp < self.remaining {
            self.remaining -= qp;
            Some(q)
        } else {
            let last = (self.remaining as f32 / qp as f32 * q as f32).trunc() as i64;
            self.remaining = 0;
            Some(last)
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bank {
    pub balance: i64,
    pub loans: Vec<Loan>,
    pub history: Vec<Entry>,
    /// Game minute of the next noon payment run (`game_time` + `payment_timer`, spec 7.5);
    /// `None` until a loan is taken or a save sets it.
    pub next_run_min: Option<u32>,
}

/// The next minute 720 of a day (12:00, `G` = 0 with stock data) after `now_min` (spec 7.5).
pub fn next_noon(now_min: u32) -> u32 {
    let day = now_min - now_min % DAY_MIN;
    if now_min % DAY_MIN < 720 {
        day + 720
    } else {
        day + DAY_MIN + 720
    }
}

impl Bank {
    pub fn new(balance: i64) -> Self {
        Bank {
            balance,
            loans: Vec::new(),
            history: Vec::with_capacity(256),
            next_run_min: None,
        }
    }

    pub fn book(&mut self, game_min: u32, amount: i64, reason: Reason) {
        if amount == 0 {
            return;
        }
        self.balance += amount;
        self.history.push(Entry {
            game_min,
            amount,
            reason,
        });
    }

    /// Books the money a rules event takes; other events are not money.
    pub fn book_rules(&mut self, game_min: u32, e: &RulesEvent) {
        if let RulesEvent::Money { reason, amount } = e {
            self.book(game_min, -amount, Reason::Rules(*reason));
        }
    }

    /// Takes loan offer `i` of `bank_data`.
    pub fn take_loan(&mut self, d: &EconomyDefs, i: usize, now_min: u32) -> Option<&Loan> {
        let offer = d.loans.get(i)?;
        self.loans.push(Loan::new(offer, now_min));
        self.book(now_min, offer.amount, Reason::LoanTaken);
        self.next_run_min.get_or_insert(next_noon(now_min));
        self.loans.last()
    }

    /// Runs every noon payment run up to `now_min` (spec 7.5): in each, every loan at least
    /// 1440 minutes old pays one day (section 5); the run's total is one history line.
    pub fn advance(&mut self, now_min: u32) {
        let Some(mut t) = self.next_run_min else {
            return;
        };
        while t <= now_min {
            let mut paid = 0;
            for l in &mut self.loans {
                if t > l.time_stamp && t - l.time_stamp >= DAY_MIN {
                    paid += l.pay_day().unwrap_or(0);
                }
            }
            self.book(t, -paid, Reason::LoanPayment);
            self.loans.retain(|l| l.remaining > 0);
            t += DAY_MIN;
        }
        self.next_run_min = Some(t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::defs::fixture::defs;

    /// Spec 5 example: 10000 at 0.23 for 4 weeks: W 2528, Q 362, Qp 358; 27 full days, then 337.
    /// Taken at 10:00, so the first noon (120 min old) skips and day n pays at noon of day n.
    #[test]
    fn spec_loan_example() {
        let d = defs();
        let mut b = Bank::new(0);
        let l = *b.take_loan(&d, 0, 600).unwrap();
        assert_eq!(
            (l.weekly(), l.daily(), l.daily_principal()),
            (2528, 362, 358)
        );
        assert_eq!(b.balance, 10000);
        b.advance(720 + 27 * DAY_MIN);
        assert_eq!(b.balance, 10000 - 27 * 362);
        assert_eq!(b.loans[0].remaining, 334);
        b.advance(720 + 28 * DAY_MIN);
        assert_eq!(b.balance, 10000 - 27 * 362 - 337);
        assert!(b.loans.is_empty());
        assert_eq!(
            b.history
                .iter()
                .filter(|e| e.reason == Reason::LoanPayment)
                .count(),
            28
        );
    }

    /// Spec 7.5: taken at 10:03 pays first at noon the next day; taken at 12:30 skips the next
    /// noon (1410 min old) and pays the noon after.
    #[test]
    fn first_payment_waits_a_full_day() {
        let d = defs();
        let mut b = Bank::new(0);
        b.take_loan(&d, 0, 603);
        b.advance(720 + DAY_MIN - 1);
        assert_eq!(b.balance, 10000);
        b.advance(720 + DAY_MIN);
        assert_eq!(b.balance, 10000 - 362);

        let mut b = Bank::new(0);
        b.take_loan(&d, 0, 750);
        b.advance(720 + DAY_MIN);
        assert_eq!(b.balance, 10000);
        b.advance(720 + 2 * DAY_MIN);
        assert_eq!(b.balance, 10000 - 362);
    }

    #[test]
    fn rules_money_goes_out() {
        let mut b = Bank::new(1000);
        b.book_rules(
            5,
            &RulesEvent::Money {
                reason: MoneyReason::Fuel,
                amount: 250,
            },
        );
        b.book_rules(5, &RulesEvent::OutOfFuel);
        assert_eq!(b.balance, 750);
        assert_eq!(b.history.len(), 1);
    }
}
