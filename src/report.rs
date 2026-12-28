use serde_json::{Value, json};
use std::io::Write;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

use crate::{
    addons,
    calendar::{self, sailing_url},
    cli::{Command, Target},
    client::{CALENDARS, Client, DIRECTORY, MCP, Tool},
    compare::{self, Snapshot},
    error::{Error, Result},
    fares,
    prices::{self, Sailing, dollars},
    state::{PendingSave, State},
};

const VERIFY: &str = "Public USD prices from CruiseMeter. Confirm eligibility and final totals with Royal Caribbean.";
const FARE_UNIT: &str =
    "Per person for the entire sailing, including taxes and fees. Daily gratuities may be extra.";
const ADDON_UNIT: &str = "Use the unit on each item. The displayed price already reflects the offer. Check taxes, gratuities and conditions at checkout.";

pub struct Report {
    pub data: Value,
    pub lines: Vec<String>,
    pending: Option<PendingSave>,
}

impl Report {
    fn new(data: Value, lines: Vec<String>) -> Self {
        Self {
            data,
            lines,
            pending: None,
        }
    }

    pub fn deliver(self, mut out: impl Write, json: bool) -> Result<()> {
        let result = if json {
            writeln!(out, "{}", self.data)
        } else {
            self.lines
                .iter()
                .try_for_each(|line| writeln!(out, "{}", prices::clean(line)))
        };
        result.and_then(|_| out.flush()).map_err(|_| {
            Error::new(
                1,
                "output",
                "Could not write the full result. The baseline was kept.",
            )
        })?;
        if let Some(pending) = self.pending {
            pending.commit()?;
        }
        Ok(())
    }

    fn priced(mut self, url: String, collected: &str, fare: bool) -> Result<Self> {
        let (zoned, timestamp) = compare::collected_time(collected).ok_or_else(Error::format)?;
        let age_warning = OffsetDateTime::now_utc().unix_timestamp() - timestamp > 48 * 60 * 60;
        self.data["source"] = json!({"name":"CruiseMeter","url":url,"scope":"public","collected_at":collected,
            "timezone_specified":zoned,"possibly_stale":age_warning});
        self.data["currency"] = json!("USD");
        self.data["price_note"] = json!(if fare { FARE_UNIT } else { ADDON_UNIT });
        self.data["verification"] = json!(VERIFY);
        if age_warning {
            self.lines
                .push("Warning: source data may be more than 48 hours old.".to_owned());
        }
        self.lines.push(format!(
            "CruiseMeter · collected {collected}{} · {url}",
            if zoned { "" } else { " (timezone unspecified)" }
        ));
        self.lines.push(VERIFY.to_owned());
        Ok(self)
    }

    fn for_sailing(mut self, sailing: &Sailing, collected: &str, fare: bool) -> Result<Self> {
        let mut url = sailing_url(sailing.sailing_id);
        if fare {
            self.data["guests"] = json!(sailing.guests);
        } else {
            url.push_str("#add-ons");
        }
        self.data["sailing"] = json!(sailing);
        self.lines.insert(0, sailing.label());
        self.priced(url, collected, fare)
    }
}

impl Command {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Doctor { .. } => "doctor",
            Self::Ships => "ships",
            Self::Sailings { .. } => "sailings",
            Self::Promotions(_) => "promotions",
            Self::Addons(_) => "addons",
            Self::Check { .. } => "check",
            Self::Fares { .. } => "fares",
            Self::FareDrops { .. } => "fare-drops",
            Self::Version => "version",
        }
    }

    fn target(&self) -> Result<Option<Target>> {
        let trip = match self {
            Self::Promotions(args) | Self::Addons(args) => &args.trip,
            Self::Check { trip, .. } | Self::Fares { trip, .. } => trip,
            _ => return Ok(None),
        };
        trip.resolve().map(Some)
    }

    fn guests(&self) -> u8 {
        match self {
            Self::Fares { guests, .. } | Self::FareDrops { guests, .. } => *guests,
            Self::Check { guests, .. } => guests.unwrap_or(2),
            _ => 2,
        }
    }

    fn plan(&self, target: &Option<Target>) -> Report {
        let mut requests = Vec::new();
        if matches!(self, Self::Ships | Self::Sailings { .. })
            || matches!(target, Some(Target::Date { .. }))
        {
            requests.push(json!({"method":"GET","url":DIRECTORY}));
            if !matches!(self, Self::Ships) {
                requests.push(json!({"method":"GET","url":format!("{CALENDARS}/<code>")}));
            }
        }
        let mut tools = Vec::new();
        if target.is_some() {
            tools.push(Tool::Sailing.name());
        }
        match self {
            Self::Promotions(_) | Self::Addons(_) | Self::Check { fares: false, .. } => {
                tools.push(Tool::Addons.name())
            }
            Self::Fares { days: Some(_), .. } => tools.push(Tool::FareHistory.name()),
            Self::FareDrops { .. } => tools.push(Tool::FareDrops.name()),
            _ => {}
        }
        if !tools.is_empty() || matches!(self, Self::Doctor { online: true }) {
            requests.push(json!({"method":"POST","url":MCP,"initialize":true,"tools":tools}));
        }
        let save = matches!(self, Self::Check { no_save: false, .. });
        let mut plan = json!({"dry_run":true,"target":target,"requests":requests,
            "would_read_baseline":matches!(self,Self::Check{..}),"would_save_baseline":save});
        match self {
            Self::Doctor { online } => plan["filters"] = json!({"online":online}),
            Self::Sailings { ship, month } => plan["target"] = json!({"ship":ship,"month":month}),
            Self::Fares { cabin, days, .. } => {
                plan["filters"] = json!({"guests":self.guests(),"cabin":cabin,"days":days})
            }
            Self::FareDrops {
                cabin,
                since,
                limit,
                ..
            } => {
                plan["filters"] =
                    json!({"guests":self.guests(),"cabin":cabin,"since":since,"limit":limit})
            }
            Self::Check { fares: true, .. } => {
                plan["filters"] = json!({"guests":self.guests(),"scope":"fares"})
            }
            Self::Check { fares: false, .. } => plan["filters"] = json!({"scope":"addons"}),
            Self::Promotions(args) | Self::Addons(args) => {
                let promos = matches!(self, Self::Promotions(_));
                plan["filters"] = json!({"category":args.effective_category(promos), "available":args.available || promos,
                    "product":args.product,"query":args.query});
            }
            Self::Version | Self::Ships => {}
        }
        let lines = vec![
            format!("Dry run of {}. No requests or local changes.", self.name()),
            plan.to_string(),
        ];
        Report::new(plan, lines)
    }

    pub fn run(&self, dry_run: bool) -> Result<Report> {
        let target = self.target()?;
        if dry_run {
            return Ok(self.plan(&target));
        }
        let now = OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .map_err(|_| Error::new(1, "clock", "Could not read the clock."))?;
        let mut report = if matches!(self, Self::Version) {
            let version = env!("CARGO_PKG_VERSION");
            Report::new(
                json!({"version":version}),
                vec![format!("royal-caribbean-cli {version}")],
            )
        } else {
            let mut client = Client::new()?;
            if let Some(target) = target {
                let sailing = prices::get_sailing(&mut client, &target, self.guests())?;
                self.trip_report(&mut client, &sailing, &now)?
            } else {
                self.fleet_report(&mut client)?
            }
        };
        if !matches!(self, Self::Version) {
            report.data["checked_at"] = json!(now);
        }
        Ok(report)
    }

    fn fleet_report(&self, client: &mut Client) -> Result<Report> {
        match self {
            Self::Doctor { online } => {
                let handshake = if *online {
                    client.initialize()?;
                    "initialized"
                } else {
                    "not_checked"
                };
                let lines = vec![
                    format!(
                        "Route: {}. Proxy required: {}.",
                        client.info.proxy, client.info.proxy_required
                    ),
                    format!(
                        "TLS verification required. Trust store: {}.",
                        client.info.trust_store
                    ),
                    if *online {
                        "MCP initialized. No price tools called.".to_owned()
                    } else {
                        "Offline check only. MCP access was not tested.".to_owned()
                    },
                ];
                Ok(Report::new(
                    json!({"network":client.info, "mcp":handshake}),
                    lines,
                ))
            }
            Self::Ships => {
                let ships = calendar::ships(client)?;
                let mut lines: Vec<_> = ships
                    .iter()
                    .map(|s| format!("{}  {}", s.code, s.name))
                    .collect();
                lines.push(format!("CruiseMeter · {DIRECTORY}"));
                Ok(Report::new(
                    json!({"source":{"name":"CruiseMeter","url":DIRECTORY},"ships":ships}),
                    lines,
                ))
            }
            Self::Sailings { ship, month } => {
                let (ship, mut dates) = calendar::sailings(client, ship)?;
                dates.retain(|d| month.as_ref().is_none_or(|m| d.sail_date.starts_with(m)));
                let url = crate::client::calendar_url(&ship.code)?;
                let mut lines = vec![ship.name.clone()];
                lines.extend(dates.iter().map(|d| {
                    format!(
                        "{}  #{}  {} nights from {} · {}",
                        d.sail_date, d.sailing_id, d.nights, d.departure_port, d.itinerary
                    )
                }));
                if dates.is_empty() {
                    lines.push("No matching departures.".into());
                }
                lines.push(format!("CruiseMeter · {url}"));
                Ok(Report::new(
                    json!({"source":{"name":"CruiseMeter","url":url},"ship":ship,"sailings":dates}),
                    lines,
                ))
            }
            Self::FareDrops {
                cabin,
                guests,
                since,
                limit,
            } => {
                let drops = fares::drops(client, *cabin, *guests, *since, *limit)?;
                let mut lines = vec![format!(
                    "Royal Caribbean · {} · {guests} adult(s) · {}",
                    cabin.key(),
                    FARE_UNIT
                )];
                lines.extend(drops.items.iter().map(|d| {
                    format!(
                        "{} · {} · {} → {} (down {}) · {}",
                        d.ship,
                        d.sail_date,
                        dollars(d.previous_cents),
                        dollars(d.price_cents),
                        dollars(d.drop_cents),
                        d.url
                    )
                }));
                if drops.items.is_empty() {
                    lines.push("No matching fare drops.".into());
                }
                let mut data = json!(drops);
                data["guests"] = json!(guests);
                data["cabin"] = json!(cabin);
                data["since"] = json!(since);
                Report::new(data, lines).priced(DIRECTORY.to_owned(), &drops.compared.today, true)
            }
            _ => unreachable!(),
        }
    }

    fn trip_report(&self, client: &mut Client, sailing: &Sailing, now: &str) -> Result<Report> {
        match self {
            Self::Promotions(args) | Self::Addons(args) => {
                let catalog = addons::get(client, sailing)?;
                let promos = matches!(self, Self::Promotions(_));
                let filtered = addons::filter(&catalog.items, args, promos);
                let mut lines: Vec<_> = filtered.iter().map(|q| q.line()).collect();
                if lines.is_empty() {
                    lines.push("No matching items in the published data.".into());
                }
                let mut data =
                    json!({"items":filtered,"count":filtered.len(),"coverage":catalog.coverage});
                if !promos
                    && args.category.is_none()
                    && args.query.is_none()
                    && args.product.is_none()
                    && !args.available
                {
                    data["other_categories"] = json!(catalog.other_categories);
                    for o in &catalog.other_categories {
                        let from = o
                            .lowest_price_cents
                            .map(|c| format!(" · from {}", dollars(c)))
                            .unwrap_or_default();
                        lines.push(format!("{} · {} other listings{from}", o.category, o.items));
                    }
                }
                if !catalog.coverage.truncated_days.is_empty() {
                    lines.push("Some days have more excursions than the provider lists.".into());
                }
                Report::new(data, lines).for_sailing(sailing, &catalog.collected_at, false)
            }
            Self::Fares { cabin, days, .. } => {
                let rows = fares::prices(client, sailing, *cabin, *days)?;
                let mut lines = vec![format!("{} adult(s) · {}", sailing.guests, FARE_UNIT)];
                for row in &rows {
                    let mut line = row.quote.line();
                    if let Some(low) = row.lowest_tracked_cents {
                        line.push_str(&format!(" · tracked low {}", dollars(low)));
                    }
                    lines.push(line);
                    if let Some(history) = &row.history {
                        lines.extend(
                            history.iter().map(|h| {
                                format!("  {}  {}", h.date, dollars(h.lowest_price_cents))
                            }),
                        );
                    }
                }
                if rows.is_empty() {
                    lines.push("No quoted cabins for this selection.".into());
                }
                Report::new(json!({"items":rows}), lines).for_sailing(
                    sailing,
                    &sailing.collected_at,
                    true,
                )
            }
            Self::Check { fares, no_save, .. } => check(client, sailing, now, *fares, !*no_save),
            _ => unreachable!(),
        }
    }
}

fn check(
    client: &mut Client,
    sailing: &Sailing,
    now: &str,
    fare: bool,
    save: bool,
) -> Result<Report> {
    let (items, collected, coverage) = if fare {
        let rows = fares::prices(client, sailing, None, None)?;
        (
            rows.into_iter().map(|r| r.quote).collect(),
            sailing.collected_at.clone(),
            None,
        )
    } else {
        let catalog = addons::get(client, sailing)?;
        (catalog.items, catalog.collected_at, Some(catalog.coverage))
    };
    let current = Snapshot::new(
        sailing,
        fare.then_some(sailing.guests),
        now.to_owned(),
        collected,
        items,
    );
    let state = State::open(&current, save)?;
    let old = state.read()?;
    let comparison = compare::compare(old.as_ref(), &current)?;
    let mut lines = vec![if comparison.baseline {
        format!(
            "First observation · {} items · no earlier price to compare",
            comparison.tracked
        )
    } else {
        format!(
            "{} listing updates · {} price drops · {} tracked",
            comparison.changes.len(),
            comparison.drops,
            comparison.tracked
        )
    }];
    if comparison.no_longer_listed > 0 {
        lines.push(format!(
            "{} previously seen listings missing. Availability is unknown.",
            comparison.no_longer_listed
        ));
    }
    if comparison.ambiguous_items > 0 {
        lines.push(format!(
            "{} listings skipped because their matches are ambiguous.",
            comparison.ambiguous_items
        ));
    }
    if let Some(c) = &coverage
        && !c.truncated_days.is_empty()
    {
        lines.push(format!(
            "Incomplete excursion coverage on days {:?}.",
            c.truncated_days
        ));
    }
    for change in &comparison.changes {
        let amount = change
            .drop_cents
            .map(|v| format!(" (down {})", dollars(v)))
            .unwrap_or_default();
        lines.push(format!(
            "{}{amount} · {}",
            change.events.join(", "),
            change.current.line()
        ));
    }
    lines.push(if save {
        "Baseline saved.".into()
    } else {
        "Baseline unchanged.".into()
    });
    let mut data = json!(comparison);
    data["scope"] = json!(if fare { "fares" } else { "addons" });
    data["saved"] = json!(save);
    if let Some(coverage) = coverage {
        data["coverage"] = json!(coverage);
    }
    let mut report = Report::new(data, lines).for_sailing(sailing, &current.collected_at, fare)?;
    if save {
        report.pending = Some(state.stage(&current)?);
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::snapshot;
    use std::io;

    struct BrokenCollector(bool);

    impl Write for BrokenCollector {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if self.0 {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Err(io::ErrorKind::WriteZero.into())
        }
    }

    #[test]
    fn failed_write_or_flush_preserves_the_drop_for_retry() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("state");
        let mut prices = snapshot();
        State::at(&dir, &prices, true)
            .unwrap()
            .stage(&prices)
            .unwrap()
            .commit()
            .unwrap();
        prices.items[0].price_cents = Some(1600);

        let attempt = || {
            let state = State::at(&dir, &prices, true).unwrap();
            let previous = state.read().unwrap();
            let comparison = compare::compare(previous.as_ref(), &prices).unwrap();
            assert_eq!(comparison.drops, 1);
            let mut report = Report::new(json!(comparison), vec!["price drop".into()]);
            report.pending = Some(state.stage(&prices).unwrap());
            report
        };
        assert!(attempt().deliver(BrokenCollector(true), true).is_err());
        assert!(attempt().deliver(BrokenCollector(false), false).is_err());
        let mut sink = Vec::new();
        attempt().deliver(&mut sink, true).unwrap();
        let delivered: Value = serde_json::from_slice(&sink).unwrap();
        assert_eq!(delivered["changes"][0]["drop_cents"], 399);
        let saved = State::at(&dir, &prices, false).unwrap().read().unwrap();
        assert_eq!(compare::compare(saved.as_ref(), &prices).unwrap().drops, 0);
    }
}
