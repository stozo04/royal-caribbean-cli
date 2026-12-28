use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    cli::{Category, Offers},
    client::{Client, Tool},
    error::{Error, Result},
    prices::{Kind, Quote, Sailing, Usd, clean},
};

#[derive(Debug, Deserialize)]
struct Addons {
    sailing_id: u32,
    nights: u16,
    collected_at: String,
    packages: Vec<Package>,
    cruise_line_excursions: Vec<ExcursionDay>,
    #[serde(default)]
    other: Vec<Other>,
}

#[derive(Debug, Deserialize)]
struct Package {
    product_id: u32,
    kind: Kind,
    title: String,
    price: Option<Usd>,
    sold: String,
    for_the_cruise: Option<Usd>,
    price_on_board: Option<Usd>,
    promotion: Option<String>,
    sold_out: bool,
}

#[derive(Debug, Deserialize)]
struct ExcursionDay {
    day: u16,
    excursions: usize,
    cheapest: Vec<Excursion>,
}

#[derive(Debug, Deserialize)]
struct Excursion {
    title: String,
    price: Option<Usd>,
    price_on_board: Option<Usd>,
    sold_out: bool,
}

#[derive(Debug, Deserialize)]
struct Other {
    category: String,
    items: usize,
    lowest_price: Option<Usd>,
}

#[derive(Debug, Serialize)]
pub struct CategorySummary {
    pub category: String,
    pub items: usize,
    pub lowest_price_cents: Option<u64>,
}

#[derive(Debug, Serialize)]
pub struct Coverage {
    pub packages: usize,
    pub excursions_listed: usize,
    pub excursions_reported: usize,
    pub truncated_days: Vec<u16>,
}

pub struct Catalog {
    pub collected_at: String,
    pub coverage: Coverage,
    pub other_categories: Vec<CategorySummary>,
    pub items: Vec<Quote>,
}

pub fn get(client: &mut Client, sailing: &Sailing) -> Result<Catalog> {
    let data: Addons = client.read(
        Tool::Addons,
        json!({"sailing_id":sailing.sailing_id, "excursions_per_day":50}),
    )?;
    data.catalog(sailing)
}

impl Addons {
    fn catalog(self, sailing: &Sailing) -> Result<Catalog> {
        if self.sailing_id != sailing.sailing_id || self.nights != sailing.nights {
            return Err(Error::source(
                "The add-ons did not match this sailing. Try again later.",
            ));
        }
        let mut coverage = Coverage {
            packages: self.packages.len(),
            excursions_listed: 0,
            excursions_reported: 0,
            truncated_days: vec![],
        };
        let mut items = Vec::new();
        for p in self.packages {
            if p.product_id == 0
                || p.sold.trim().is_empty()
                || matches!(p.kind, Kind::Excursion | Kind::Fare)
            {
                return Err(Error::format());
            }
            items.push(Quote {
                kind: p.kind,
                title: clean(&p.title),
                price_cents: p.price.map(|v| v.0),
                unit: clean(&p.sold),
                available: !p.sold_out && p.price.is_some(),
                product_id: Some(p.product_id),
                day: None,
                port: None,
                cruise_total_cents: p.for_the_cruise.map(|v| v.0),
                onboard_cents: p.price_on_board.map(|v| v.0),
                promotion: p.promotion.map(|s| clean(&s)).filter(|s| !s.is_empty()),
            });
        }
        for group in self.cruise_line_excursions {
            if group.day == 0
                || group.cheapest.len() > group.excursions
                || group.cheapest.len() > 50
            {
                return Err(Error::format());
            }
            if group.cheapest.len() < group.excursions {
                coverage.truncated_days.push(group.day);
            }
            coverage.excursions_reported += group.excursions;
            coverage.excursions_listed += group.cheapest.len();
            let port = sailing
                .days
                .iter()
                .find(|d| d.day == group.day)
                .map(|d| clean(&d.port));
            for tour in group.cheapest {
                items.push(Quote {
                    kind: Kind::Excursion,
                    title: clean(&tour.title),
                    price_cents: tour.price.map(|v| v.0),
                    unit: "per adult, per excursion".to_owned(),
                    available: !tour.sold_out && tour.price.is_some(),
                    product_id: None,
                    day: Some(group.day),
                    port: port.clone(),
                    cruise_total_cents: None,
                    onboard_cents: tour.price_on_board.map(|v| v.0),
                    promotion: None,
                });
            }
        }
        if items
            .iter()
            .any(|q| q.title.is_empty() || q.unit.is_empty())
        {
            return Err(Error::format());
        }
        let other_categories = self
            .other
            .into_iter()
            .map(|o| CategorySummary {
                category: clean(&o.category),
                items: o.items,
                lowest_price_cents: o.lowest_price.map(|v| v.0),
            })
            .collect();
        Ok(Catalog {
            collected_at: self.collected_at,
            coverage,
            other_categories,
            items,
        })
    }
}

impl Offers {
    pub fn effective_category(&self, promotions: bool) -> Category {
        self.category.unwrap_or(if promotions {
            Category::Packages
        } else {
            Category::All
        })
    }
}

pub fn filter<'a>(items: &'a [Quote], args: &Offers, promotions: bool) -> Vec<&'a Quote> {
    let category = args.effective_category(promotions);
    let query = args.query.as_ref().map(|q| q.to_lowercase());
    items
        .iter()
        .filter(|q| {
            let category_matches = match category {
                Category::All => true,
                Category::Packages => q.product_id.is_some(),
                Category::Beverage => q.kind == Kind::Beverage,
                Category::Internet => q.kind == Kind::Internet,
                Category::Dining => q.kind == Kind::Dining,
                Category::Excursion => q.kind == Kind::Excursion,
            };
            category_matches
                && (!promotions || q.is_offer())
                && (!args.available || q.available)
                && args.product.is_none_or(|p| q.product_id == Some(p.get()))
                && query
                    .as_ref()
                    .is_none_or(|s| q.display_title().to_lowercase().contains(s))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{cli::Trip, fixtures};

    fn offers() -> Offers {
        Offers {
            trip: Trip {
                sailing: None,
                ship: None,
                date: None,
            },
            category: None,
            query: None,
            product: None,
            available: false,
        }
    }

    fn catalog() -> Catalog {
        serde_json::from_value::<Addons>(fixtures::addons())
            .unwrap()
            .catalog(&fixtures::sailing())
            .unwrap()
    }

    #[test]
    fn preserves_offer_unit_and_totals_without_applying_a_second_discount() {
        let data = catalog();
        let promos = filter(&data.items, &offers(), true);
        assert_eq!(promos.len(), 1);
        assert_eq!(promos[0].price_cents, Some(5405));
        assert_eq!(promos[0].cruise_total_cents, Some(27025));
        assert_eq!(promos[0].promotion.as_deref(), Some("Second guest 50% off"));
        assert_eq!(promos[0].unit, "per guest, per day");
        assert_eq!(data.other_categories[0].items, 11);
        assert_eq!(data.other_categories[0].lowest_price_cents, Some(1775));
        assert_eq!(data.coverage.truncated_days, vec![2]);
        assert_eq!(data.coverage.excursions_reported, 55);
        assert_eq!(data.coverage.excursions_listed, 2);
    }

    #[test]
    fn stock_category_port_and_product_filters_are_local_and_distinct() {
        let data = catalog();
        let mut args = offers();
        assert_eq!(filter(&data.items, &args, false).len(), 4);
        args.available = true;
        assert_eq!(filter(&data.items, &args, false).len(), 3);
        args.category = Some(Category::Excursion);
        args.query = Some("SAMPLE PORT".into());
        assert_eq!(filter(&data.items, &args, true).len(), 1);
        args.query = Some("sold".into());
        assert!(filter(&data.items, &args, true).is_empty());
        args.available = false;
        assert_eq!(filter(&data.items, &args, false).len(), 1);
        args.category = Some(Category::Internet);
        args.query = None;
        assert!(filter(&data.items, &args, true).is_empty());
        args.product = std::num::NonZeroU32::new(2);
        assert_eq!(filter(&data.items, &args, false).len(), 1);
    }

    #[test]
    fn rejects_bad_identity_and_inventory() {
        let mut a: Addons = serde_json::from_value(fixtures::addons()).unwrap();
        a.sailing_id = 43;
        assert!(a.catalog(&fixtures::sailing()).is_err());
        let mut a: Addons = serde_json::from_value(fixtures::addons()).unwrap();
        a.cruise_line_excursions[0].excursions = 1;
        assert!(a.catalog(&fixtures::sailing()).is_err());
    }
}
