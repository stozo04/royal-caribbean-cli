use scraper::{Html, Selector};
use serde::Serialize;
use time::{Date, macros::format_description};

use crate::{
    client::Client,
    error::{Error, Result},
};

#[derive(Debug, Clone, Serialize)]
pub struct Ship {
    pub code: String,
    pub name: String,
}

#[derive(Debug, Serialize)]
pub struct Departure {
    pub sailing_id: u32,
    pub sail_date: String,
    pub itinerary: String,
    pub nights: u16,
    pub departure_port: String,
    pub url: String,
}

pub fn sailing_url(id: u32) -> String {
    format!("https://cruisemeter.com/sailing/{id}")
}

pub fn ships(client: &Client) -> Result<Vec<Ship>> {
    parse_ships(&client.directory()?)
}

pub fn sailings(client: &Client, query: &str) -> Result<(Ship, Vec<Departure>)> {
    let fleet = ships(client)?;
    let ship = find_ship(&fleet, query)?;
    let calendar = parse_calendar(&client.calendar(&ship.code)?)?;
    Ok((ship.clone(), calendar))
}

fn parse_ships(html: &str) -> Result<Vec<Ship>> {
    let page = Html::parse_document(html);
    let cards = Selector::parse("a.ship-card[href^='/ships/royal/']").unwrap();
    let names = Selector::parse(".ship-card-name").unwrap();
    let mut ships = Vec::new();
    for card in page.select(&cards) {
        let code = card
            .attr("href")
            .and_then(|s| s.strip_prefix("/ships/royal/"))
            .ok_or_else(Error::format)?;
        crate::client::calendar_url(code)?;
        let label = card
            .select(&names)
            .next()
            .ok_or_else(Error::format)?
            .text()
            .collect::<String>();
        let label = label.trim().trim_end_matches(" of the Seas");
        if label.is_empty() || !label.chars().all(|c| c.is_ascii_alphabetic() || c == ' ') {
            return Err(Error::format());
        }
        ships.push(Ship {
            code: code.to_owned(),
            name: format!("{label} of the Seas"),
        });
    }
    if ships.is_empty() {
        return Err(Error::format());
    }
    ships.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(ships)
}

fn find_ship<'a>(fleet: &'a [Ship], query: &str) -> Result<&'a Ship> {
    let matching: Vec<_> = fleet
        .iter()
        .filter(|s| {
            s.code.eq_ignore_ascii_case(query)
                || s.name.eq_ignore_ascii_case(query)
                || s.name
                    .trim_end_matches(" of the Seas")
                    .eq_ignore_ascii_case(query)
        })
        .collect();
    match matching.as_slice() {
        [ship] => Ok(ship),
        [] => Err(Error::usage(
            "Unknown ship. Run ships --json for supported names and codes.",
        )),
        _ => Err(Error::source(
            "Ambiguous ship. Use its numeric public sailing ID instead.",
        )),
    }
}

fn parse_calendar(html: &str) -> Result<Vec<Departure>> {
    let page = Html::parse_document(html);
    let rows = Selector::parse("table tbody tr").unwrap();
    let cells = Selector::parse("td").unwrap();
    let link = Selector::parse("a.view-link[href^='/sailing/']").unwrap();
    let mut departures = Vec::new();
    for row in page.select(&rows) {
        let Some(anchor) = row.select(&link).next() else {
            continue;
        };
        let id = anchor
            .attr("href")
            .and_then(|href| href.strip_prefix("/sailing/"))
            .and_then(|s| s.parse::<u32>().ok())
            .filter(|&n| n != 0)
            .ok_or_else(Error::format)?;
        let parts: Vec<String> = row
            .select(&cells)
            .take(4)
            .map(|el| {
                el.text()
                    .collect::<String>()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect();
        let [itinerary, date, nights, port] = parts.as_slice() else {
            return Err(Error::format());
        };
        let date = Date::parse(
            date,
            format_description!("[month repr:short] [day padding:none], [year]"),
        )
        .map_err(|_| Error::format())?;
        departures.push(Departure {
            sailing_id: id,
            sail_date: date.to_string(),
            itinerary: itinerary.clone(),
            nights: nights.parse().map_err(|_| Error::format())?,
            departure_port: port.clone(),
            url: sailing_url(id),
        });
    }
    if departures.is_empty() {
        return Err(Error::source(
            "No public ship calendar available. Try a public CruiseMeter --sailing ID.",
        ));
    }
    Ok(departures)
}

pub fn on_date(calendar: &[Departure], date: &str) -> Result<u32> {
    let mut hits = calendar.iter().filter(|d| d.sail_date == date);
    let first = hits.next().ok_or(Error::new(
        2,
        "no_sailing",
        "No exact sailing for this date. Check sailings --ship NAME --month YYYY-MM.",
    ))?;
    if hits.next().is_some() {
        return Err(Error::usage(
            "Multiple departures on this date. Select a public --sailing ID.",
        ));
    }
    Ok(first.sailing_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_names_and_codes_only() {
        let ships = parse_ships(r#"<a class="ship-card" href="/ships/royal/IC"><div class="ship-card-name">Icon</div></a>"#).unwrap();
        for q in ["ic", "ICON", "Icon of the Seas"] {
            assert_eq!(find_ship(&ships, q).unwrap().code, "IC");
        }
        assert!(find_ship(&ships, "Ico").is_err());
        assert!(parse_ships("<a class=ship-card href='/ships/royal/../host'>mock</a>").is_err());
    }

    #[test]
    fn links_are_ids_not_navigation() {
        let row = "<tr><td>A &amp; B</td><td>Jan 2, 2030</td><td>5</td><td>Port</td><td><a class='view-link' href='/sailing/42'>View</a></td></tr>";
        let html = format!("<table>{row}</table>");
        let dates = parse_calendar(&html).unwrap();
        assert_eq!(dates[0].itinerary, "A & B");
        assert_eq!(on_date(&dates, "2030-01-02").unwrap(), 42);
        assert!(on_date(&dates, "2030-01-03").is_err());
        assert!(parse_calendar(&html.replace("/sailing/42", "https://invalid.test/")).is_err());
        let duplicates = parse_calendar(&format!("<table>{row}{row}</table>")).unwrap();
        assert!(on_date(&duplicates, "2030-01-02").is_err());
    }
}
