use clap::{Args, Parser, Subcommand, ValueEnum};
use serde::Serialize;
use std::num::NonZeroU32;
use time::{Date, macros::format_description};

use crate::error::{Error, Result};

pub const SAILING_ENV: &str = "ROYAL_CARIBBEAN_SAILING_ID";

#[derive(Debug, Parser)]
#[command(
    version,
    about,
    after_help = "Select a trip with --ship NAME --date YYYY-MM-DD or --sailing ID.\nUse only a public CruiseMeter ID. Never enter a reservation number."
)]
pub struct Cli {
    /// Emit one machine-readable JSON document
    #[arg(long, global = true)]
    pub json: bool,
    /// Validate and show the plan without network requests or file access
    #[arg(long, global = true)]
    pub dry_run: bool,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Check proxy and CA configuration locally, without selecting a trip
    Doctor {
        /// Also complete one MCP handshake, only where access is allowed
        #[arg(long)]
        online: bool,
    },
    /// List Royal Caribbean ships with their public lookup codes
    Ships,
    /// Find sailing IDs for a ship
    Sailings {
        #[arg(long, value_parser = ship)]
        ship: String,
        /// Restrict the calendar to YYYY-MM
        #[arg(long, value_parser = month)]
        month: Option<String>,
    },
    /// Available package promotions and savings against onboard prices
    #[command(visible_alias = "promos")]
    Promotions(Offers),
    /// All listed packages and shore excursions, including sold-out items
    Addons(Offers),
    /// Compare with the previous local check and save the latest prices
    Check {
        #[command(flatten)]
        trip: Trip,
        /// Compare cabin fares instead of add-ons, using a separate baseline
        #[arg(long)]
        fares: bool,
        /// Adults sharing the cabin (1–4, default 2)
        #[arg(long, requires = "fares", value_parser = clap::value_parser!(u8).range(1..=4))]
        guests: Option<u8>,
        /// Read the baseline without updating it
        #[arg(long)]
        no_save: bool,
    },
    /// Show public cabin fares and optional daily lows for the sailing
    Fares {
        #[command(flatten)]
        trip: Trip,
        #[arg(long, default_value_t = 2, value_parser = clap::value_parser!(u8).range(1..=4))]
        guests: u8,
        #[arg(long)]
        cabin: Option<Cabin>,
        /// Include up to this many recent days of fare history
        #[arg(long, value_parser = clap::value_parser!(u16).range(1..=400))]
        days: Option<u16>,
    },
    /// Biggest public cabin fare drops across Royal Caribbean sailings
    FareDrops {
        #[arg(long, default_value = "balcony")]
        cabin: Cabin,
        #[arg(long, default_value_t = 2, value_parser = clap::value_parser!(u8).range(1..=2))]
        guests: u8,
        #[arg(long, default_value = "yesterday")]
        since: Since,
        #[arg(long, default_value_t = 10, value_parser = clap::value_parser!(u8).range(1..=25))]
        limit: u8,
    },
    /// Show CLI and JSON schema versions
    Version,
}

#[derive(Debug, Args)]
pub struct Offers {
    #[command(flatten)]
    pub trip: Trip,
    /// Default is packages for promotions, all for addons
    #[arg(long)]
    pub category: Option<Category>,
    /// Case-insensitive title or port substring, applied locally
    #[arg(long, value_parser = non_empty)]
    pub query: Option<String>,
    /// Select one package by its public product ID
    #[arg(long)]
    pub product: Option<NonZeroU32>,
    /// Only options the provider lists as available
    #[arg(long)]
    pub available: bool,
}

#[derive(Debug, Args)]
pub struct Trip {
    /// Public CruiseMeter sailing ID, never a booking number
    #[arg(long, conflicts_with_all = ["ship", "date"])]
    pub sailing: Option<NonZeroU32>,
    /// Royal Caribbean ship name or two-letter code
    #[arg(long, requires = "date", value_parser = ship)]
    pub ship: Option<String>,
    /// Departure date (YYYY-MM-DD)
    #[arg(long, requires = "ship", value_parser = date)]
    pub date: Option<String>,
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(untagged)]
pub enum Target {
    Id { sailing_id: u32 },
    Date { ship: String, date: String },
}

impl Trip {
    pub fn resolve(&self) -> Result<Target> {
        if let Some(id) = self.sailing {
            return Ok(Target::Id {
                sailing_id: id.get(),
            });
        }
        if let (Some(ship), Some(date)) = (&self.ship, &self.date) {
            return Ok(Target::Date {
                ship: ship.clone(),
                date: date.clone(),
            });
        }
        let id = std::env::var(SAILING_ENV)
            .ok().and_then(|s| s.parse::<NonZeroU32>().ok())
            .ok_or(Error::new(78, "missing_sailing",
                "Supply --ship NAME --date YYYY-MM-DD or --sailing ID, or export ROYAL_CARIBBEAN_SAILING_ID with a public CruiseMeter ID."))?;
        Ok(Target::Id {
            sailing_id: id.get(),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    All,
    Packages,
    Beverage,
    Internet,
    Dining,
    Excursion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Cabin {
    Interior,
    OceanView,
    Balcony,
    Suite,
}

impl Cabin {
    pub fn key(self) -> &'static str {
        match self {
            Self::Interior => "interior",
            Self::OceanView => "ocean_view",
            Self::Balcony => "balcony",
            Self::Suite => "suite",
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Since {
    Today,
    Yesterday,
}

fn non_empty(s: &str) -> std::result::Result<String, &'static str> {
    if s.trim().is_empty() || s.len() > 256 || s.chars().any(char::is_control) {
        Err("expected 1–256 printable characters")
    } else {
        Ok(s.trim().to_owned())
    }
}

fn ship(s: &str) -> std::result::Result<String, &'static str> {
    let s = non_empty(s)?;
    if s.len() > 64 || !s.chars().all(|c| c.is_ascii_alphabetic() || c == ' ') {
        return Err("use a ship name or a two-letter code");
    }
    Ok(s.split_whitespace().collect::<Vec<_>>().join(" "))
}

pub fn parse_date(s: &str) -> Option<Date> {
    if s.len() != 10 {
        return None;
    }
    Date::parse(s, format_description!("[year]-[month]-[day]")).ok()
}

fn date(s: &str) -> std::result::Result<String, &'static str> {
    parse_date(s)
        .filter(|d| d.year() > 0)
        .map(|d| d.to_string())
        .ok_or("use a valid YYYY-MM-DD date")
}

fn month(s: &str) -> std::result::Result<String, &'static str> {
    date(&format!("{s}-01"))
        .map(|_| s.to_owned())
        .map_err(|_| "use a valid YYYY-MM month")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_clap_tree() {
        use clap::CommandFactory;
        Cli::command().debug_assert();
    }

    #[test]
    fn rejects_paths_and_bad_dates() {
        for s in ["../foo", "a/b", "http://fake", "ABC123", "   "] {
            assert!(ship(s).is_err());
        }
        for s in ["2029-02-29", "2028-2-09", "2027-01-32", "2027-13-01"] {
            assert!(date(s).is_err());
        }
        assert!(date("2028-02-29").is_ok());
        assert!(month("2029-13").is_err());
        assert!(month("+2028-03").is_err());
    }
}
