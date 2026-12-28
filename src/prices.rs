use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Number, json};
use time::OffsetDateTime;

use crate::{
    calendar::{on_date, sailings},
    cli::{Target, parse_date},
    client::{Client, Tool},
    error::{Error, Result},
};

/// Convert the provider's USD amounts exactly once, before any comparisons.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(try_from = "Number")]
pub struct Usd(pub u64);

impl TryFrom<Number> for Usd {
    type Error = &'static str;

    fn try_from(amount: Number) -> std::result::Result<Self, Self::Error> {
        let text = amount.to_string();
        let (major, minor) = text.split_once('.').unwrap_or((&text, ""));
        if minor.len() > 2 || !minor.bytes().all(|b| b.is_ascii_digit()) {
            return Err("invalid USD precision");
        }
        let major = major.parse::<u64>().map_err(|_| "invalid USD amount")?;
        let minor = format!("{minor:0<2}")
            .parse::<u64>()
            .map_err(|_| "invalid USD cents")?;
        if major > 100_000_000 {
            return Err("price outside supported range");
        }
        Ok(Self(major * 100 + minor))
    }
}

pub fn dollars(cents: u64) -> String {
    format!("${}.{:02}", cents / 100, cents % 100)
}

pub fn clean(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Sailing {
    pub sailing_id: u32,
    pub ship: String,
    pub sail_date: String,
    pub nights: u16,
    pub itinerary: String,
    pub departure_port: String,
    #[serde(skip_serializing)]
    pub cruise_line: String,
    #[serde(skip_serializing)]
    pub guests: u8,
    #[serde(skip_serializing)]
    pub collected_at: String,
    #[serde(skip_serializing)]
    pub days: Vec<Day>,
    #[serde(skip_serializing)]
    pub prices: BTreeMap<String, Fare>,
    #[serde(default, skip_serializing)]
    sailed: bool,
}

#[derive(Debug, Deserialize)]
pub struct Day {
    pub day: u16,
    pub port: String,
}

#[derive(Debug, Deserialize)]
pub struct Fare {
    pub price: Option<Usd>,
    pub taxes_fees: Option<Usd>,
    pub reading: Option<Reading>,
}

#[derive(Debug, Deserialize)]
pub struct Reading {
    pub lowest_tracked: Option<Usd>,
    pub highest_tracked: Option<Usd>,
}

impl Sailing {
    fn validate(&self, id: u32, guests: u8, expected: Option<(&str, &str)>) -> Result<()> {
        let date = parse_date(&self.sail_date).ok_or_else(Error::format)?;
        if self.cruise_line != "royal" {
            return Err(Error::source(
                "This sailing is not on Royal Caribbean. Check the public sailing ID.",
            ));
        }
        if self.sailing_id != id
            || self.nights == 0
            || self.guests != guests
            || self.ship.trim().is_empty()
            || expected.is_some_and(|(ship, date)| {
                !self.ship.eq_ignore_ascii_case(ship) || self.sail_date != date
            })
        {
            return Err(Error::source(
                "The sailing details did not match the request. Check the public sailing ID.",
            ));
        }
        if self.sailed || date < OffsetDateTime::now_utc().date() {
            return Err(Error::source(
                "This departure has passed. Select an upcoming sailing.",
            ));
        }
        Ok(())
    }

    pub fn label(&self) -> String {
        format!(
            "{} · {} · {} nights · {}",
            self.ship, self.sail_date, self.nights, self.itinerary
        )
    }
}

pub fn get_sailing(client: &mut Client, target: &Target, guests: u8) -> Result<Sailing> {
    let (id, expected) = match target {
        Target::Id { sailing_id } => (*sailing_id, None),
        Target::Date { ship, date } => {
            let (ship, dates) = sailings(client, ship)?;
            (on_date(&dates, date)?, Some((ship.name, date.as_str())))
        }
    };
    let sailing: Sailing = client.read(Tool::Sailing, json!({"sailing_id":id,"guests":guests}))?;
    sailing.validate(
        id,
        guests,
        expected.as_ref().map(|(name, date)| (name.as_str(), *date)),
    )?;
    Ok(sailing)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Beverage,
    Internet,
    Dining,
    Excursion,
    Fare,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Quote {
    pub kind: Kind,
    pub title: String,
    pub price_cents: Option<u64>,
    pub unit: String,
    pub available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub product_id: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub day: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cruise_total_cents: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub onboard_cents: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub promotion: Option<String>,
}

impl Quote {
    pub fn is_offer(&self) -> bool {
        self.available
            && (self.promotion.is_some()
                || matches!((self.price_cents, self.onboard_cents), (Some(a), Some(b)) if a < b))
    }

    pub fn display_title(&self) -> String {
        match (&self.day, &self.port) {
            (Some(day), Some(port)) => format!("Day {day} · {port} · {}", self.title),
            (Some(day), None) => format!("Day {day} · {}", self.title),
            _ => self.title.clone(),
        }
    }

    pub fn line(&self) -> String {
        let price = self
            .price_cents
            .map(dollars)
            .unwrap_or_else(|| "No price".to_owned());
        let mut line = format!("{}  {} {}", self.display_title(), price, self.unit);
        if let Some(total) = self.cruise_total_cents {
            line.push_str(&format!(" · {} for cruise", dollars(total)));
        }
        if let Some(onboard) = self.onboard_cents {
            line.push_str(&format!(" · {} onboard", dollars(onboard)));
        }
        if let Some(promo) = &self.promotion {
            line.push_str(&format!(" · {promo}"));
        }
        if !self.available {
            line.push_str(" · unavailable");
        }
        line
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cents_are_exact_and_reject_malformed_prices() {
        for (s, p) in [
            ("1", 100),
            ("1.2", 120),
            ("19.01", 1901),
            ("0", 0),
            ("0.29", 29),
        ] {
            assert_eq!(serde_json::from_str::<Usd>(s).unwrap().0, p);
        }
        for s in ["0.001", "-1", "1e35", "null", "false"] {
            assert!(serde_json::from_str::<Usd>(s).is_err());
        }
        assert_eq!(dollars(12304), "$123.04");
    }

    #[test]
    fn remote_text_cannot_escape_the_terminal() {
        assert_eq!(clean("a\x1b\r\nb\u{202e}"), "a b");
    }
}

#[cfg(test)]
mod sailing_tests {
    #[test]
    fn avoids_wrong_line_departure_or_occupancy() {
        let mut s = crate::fixtures::sailing();
        assert!(
            s.validate(42, 2, Some(("Test of the Seas", "2099-02-03")))
                .is_ok()
        );
        assert!(
            s.validate(42, 2, Some(("Test of the Seas", "2099-02-04")))
                .is_err()
        );
        assert!(
            s.validate(42, 2, Some(("Different Ship", "2099-02-03")))
                .is_err()
        );
        assert!(s.validate(51, 2, None).is_err());
        assert!(s.validate(42, 3, None).is_err());
        s.cruise_line = "celebrity".into();
        assert!(s.validate(42, 2, None).is_err());
        s.cruise_line = "royal".into();
        s.sailed = true;
        assert!(s.validate(42, 2, None).is_err());
        s.sailed = false;
        s.sail_date = "2000-01-01".into();
        assert!(s.validate(42, 2, None).is_err());
    }
}
