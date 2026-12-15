//! The sidebar clock and calendar share the same local date sample.
use crate::config::UiLanguage;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Navigation {
    Previous,
    Today,
    Next,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Month {
    pub year: i32,
    pub number: i32,
}

impl Month {
    pub fn days(self) -> i32 {
        let leap = self.year % 4 == 0 && (self.year % 100 != 0 || self.year % 400 == 0);
        match self.number {
            2 if leap => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        }
    }

    /// Gregorian 0001-01-01 was Monday. Columns start on Sunday.
    pub fn first_column(self) -> i32 {
        let y = self.year - 1;
        let mut days = y * 365 + y / 4 - y / 100 + y / 400;
        for number in 1..self.number {
            days += Self { number, ..self }.days();
        }
        (days + 1) % 7
    }

    pub fn label(self, lang: UiLanguage) -> String {
        match lang {
            UiLanguage::Ko => format!("{}년 {}월", self.year, self.number),
            UiLanguage::En => {
                let name = [
                    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov",
                    "Dec",
                ][(self.number - 1) as usize];
                format!("{name} {}", self.year)
            }
        }
    }
}

#[derive(Debug, Default)]
pub struct Calendar {
    today: Option<(Month, i32)>,
    browsing: Option<Month>,
}

impl Calendar {
    pub fn set_today(&mut self, year: i32, number: i32, day: i32) -> bool {
        let month = Month { year, number };
        if !(1..=9999).contains(&year)
            || !(1..=12).contains(&number)
            || !(1..=month.days()).contains(&day)
            || self.today == Some((month, day))
        {
            return false;
        }
        self.today = Some((month, day));
        if self.browsing == Some(month) {
            self.browsing = None;
        }
        true
    }

    pub fn view(&self) -> Option<Month> {
        self.browsing.or_else(|| self.today.map(|(month, _)| month))
    }

    pub fn today(&self) -> Option<(Month, i32)> {
        self.today
    }

    pub fn navigate(&mut self, action: Navigation) {
        let Some(month) = self.view() else { return };
        let delta = match action {
            Navigation::Previous => -1,
            Navigation::Next => 1,
            Navigation::Today => {
                self.browsing = None;
                return;
            }
        };
        let index = (month.year - 1) * 12 + month.number - 1 + delta;
        if (0..9999 * 12).contains(&index) {
            let next = Month {
                year: index / 12 + 1,
                number: index % 12 + 1,
            };
            self.browsing = Some(next).filter(|m| self.today.map(|(t, _)| t) != Some(*m));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Navigation::*;

    #[test]
    fn month_grid_handles_leap_centuries_and_six_rows() {
        let feb = |year| Month { year, number: 2 };
        assert_eq!(feb(1900).days(), 28);
        assert_eq!(feb(2000).days(), 29);
        assert_eq!(feb(2024).days(), 29);
        assert_eq!(feb(2100).days(), 28);
        assert_eq!(feb(2024).first_column(), 4);
        assert_eq!(feb(2026).first_column(), 0);
        let may = Month {
            year: 2026,
            number: 5,
        };
        assert_eq!(may.first_column(), 5);
        assert_eq!((may.first_column() + may.days() - 1) / 7, 5);
    }

    #[test]
    fn follow_local_midnight_except_when_browsing_another_month() {
        let mut cal = Calendar::default();
        assert_eq!(cal.view(), None);
        assert!(cal.set_today(2026, 12, 31));
        assert!(!cal.set_today(2026, 12, 31));
        cal.navigate(Next);
        let jan = Month {
            year: 2027,
            number: 1,
        };
        assert_eq!(cal.view(), Some(jan));
        cal.navigate(Previous);
        cal.set_today(2027, 1, 1);
        assert_eq!(cal.view(), Some(jan));
        cal.navigate(Previous);
        cal.set_today(2027, 2, 1);
        assert_eq!(cal.view().unwrap().label(UiLanguage::Ko), "2026년 12월");
        cal.navigate(Today);
        assert_eq!(cal.view().unwrap().label(UiLanguage::En), "Feb 2027");
        assert!(!cal.set_today(2027, 2, 29));
    }
}
