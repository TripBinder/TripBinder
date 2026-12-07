use reqwest::Client;
use serde_json::Value;
use tripbinder::{
    journey::{Coordinates, Place, SourceRef},
    sources::{
        Attraction, AttractionSource, Page, PlaceSearch, Restaurant, RestaurantSource, SourceError,
        SourceFuture,
    },
};
use url::Url;

use tripbinder_provider_support::http::{coordinates, endpoint, json, malformed};

pub struct Overpass {
    client: Client,
    endpoint: Url,
}

impl Overpass {
    pub fn new(client: Client, url: &str) -> Result<Self, SourceError> {
        Ok(Self {
            client,
            endpoint: endpoint(url)?,
        })
    }

    async fn query(&self, query: String) -> Result<Vec<Value>, SourceError> {
        let response = json(
            self.client
                .post(self.endpoint.clone())
                .form(&[("data", query)]),
        )
        .await?;
        if response.get("remark").is_some() {
            return Err(SourceError::Upstream(
                "Overpass returned an incomplete result".into(),
            ));
        }
        response
            .get("elements")
            .and_then(Value::as_array)
            .cloned()
            .ok_or_else(malformed)
    }

    async fn search(
        &self,
        request: &PlaceSearch,
        selectors: &[&str],
    ) -> Result<Vec<Value>, SourceError> {
        coordinates([&request.center])?;
        if request.cursor.is_some() {
            return Err(SourceError::Unsupported("Overpass pagination"));
        }
        if request.at.is_some() {
            return Err(SourceError::Unsupported("opening-hours filtering"));
        }
        if !(1..=50_000).contains(&request.radius_meters) || !(1..=200).contains(&request.limit) {
            return Err(SourceError::InvalidRequest(
                "radius must be 1–50000 meters and limit 1–200".into(),
            ));
        }
        let keyword = request
            .keyword
            .as_deref()
            .unwrap_or_default()
            .to_lowercase();
        let category = request.category.as_deref().unwrap_or_default();
        let mut query = String::from("[out:json][timeout:25];(");
        for selector in selectors {
            use std::fmt::Write;
            write!(
                query,
                "nwr(around:{},{},{}){}[\"name\"];",
                request.radius_meters, request.center.latitude, request.center.longitude, selector
            )
            .expect("writing to String");
        }
        query.push_str(");out center;");
        let data = self.query(query).await?;
        // User filters are applied locally to avoid embedding them in Overpass QL.
        let mut candidates = data
            .into_iter()
            .filter(|entry| {
                tag(entry, "name").is_some_and(|name| name.to_lowercase().contains(&keyword))
                    && (category.is_empty()
                        || [
                            tag(entry, "tourism"),
                            tag(entry, "cuisine"),
                            tag(entry, "amenity"),
                            tag(entry, "historic"),
                        ]
                        .into_iter()
                        .flatten()
                        .flat_map(|value| value.split(';'))
                        .any(|value| value.trim().eq_ignore_ascii_case(category)))
            })
            .collect::<Vec<_>>();
        candidates.sort_by(|left, right| {
            let distance = |entry: &Value| {
                location(entry).map_or(f64::INFINITY, |point| {
                    let lon = ((point.longitude - request.center.longitude) / 2.0)
                        .to_radians()
                        .sin();
                    let half_lat = (point.latitude - request.center.latitude).to_radians() / 2.0;
                    half_lat.sin().powi(2)
                        + request.center.latitude.to_radians().cos()
                            * point.latitude.to_radians().cos()
                            * lon.powi(2)
                })
            };
            distance(left).total_cmp(&distance(right))
        });
        candidates.truncate(usize::from(request.limit));
        Ok(candidates)
    }

    async fn details(&self, id: &SourceRef) -> Result<Value, SourceError> {
        let (kind, number) = id
            .external_id
            .split_once('/')
            .ok_or_else(|| SourceError::InvalidRequest("expected an OSM element ID".into()))?;
        let number = number
            .parse::<u64>()
            .map_err(|_| SourceError::InvalidRequest("invalid OSM element number".into()))?;
        if id.provider != "openstreetmap"
            || !matches!(kind, "node" | "way" | "relation")
            || number == 0
        {
            return Err(SourceError::InvalidRequest("invalid OSM element ID".into()));
        }
        self.query(format!(
            "[out:json][timeout:25];{kind}({number});out center;"
        ))
        .await?
        .into_iter()
        .next()
        .ok_or(SourceError::NotFound)
    }
}

fn tag<'a>(entry: &'a Value, key: &str) -> Option<&'a str> {
    entry["tags"][key].as_str()
}

fn location(entry: &Value) -> Option<Coordinates> {
    let point = entry.get("center").unwrap_or(entry);
    Some(Coordinates {
        latitude: point["lat"].as_f64()?,
        longitude: point["lon"].as_f64()?,
    })
}

fn place(entry: &Value) -> Result<Place, SourceError> {
    let kind = entry["type"].as_str().ok_or_else(malformed)?;
    if !matches!(kind, "node" | "way" | "relation") {
        return Err(malformed());
    }
    let id = format!("{kind}/{}", entry["id"].as_u64().ok_or_else(malformed)?);
    Ok(Place {
        name: tag(entry, "name").ok_or(SourceError::NotFound)?.into(),
        coordinates: location(entry),
        url: Some(
            tag(entry, "website")
                .or_else(|| tag(entry, "contact:website"))
                .map_or_else(
                    || format!("https://www.openstreetmap.org/{id}"),
                    str::to_owned,
                ),
        ),
        source: Some(SourceRef {
            provider: "openstreetmap".into(),
            external_id: id,
        }),
    })
}

const RESTAURANTS: &str = "[\"amenity\"~\"^(restaurant|cafe|fast_food)$\"]";
const ATTRACTIONS: &str =
    "[\"tourism\"~\"^(attraction|museum|gallery|viewpoint|zoo|theme_park|aquarium|artwork)$\"]";

fn restaurant(entry: &Value) -> Result<Restaurant, SourceError> {
    if !matches!(
        tag(entry, "amenity"),
        Some("restaurant" | "cafe" | "fast_food")
    ) {
        return Err(SourceError::NotFound);
    }
    Ok(Restaurant {
        place: place(entry)?,
        cuisines: tag(entry, "cuisine")
            .unwrap_or_default()
            .split(';')
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
            .collect(),
        opening_hours: tag(entry, "opening_hours").map(str::to_owned),
        rating: None,
        price_level: None,
    })
}

fn attraction(entry: &Value) -> Result<Attraction, SourceError> {
    if !matches!(
        tag(entry, "tourism"),
        Some(
            "attraction"
                | "museum"
                | "gallery"
                | "viewpoint"
                | "zoo"
                | "theme_park"
                | "aquarium"
                | "artwork"
        )
    ) && tag(entry, "historic").is_none()
    {
        return Err(SourceError::NotFound);
    }
    Ok(Attraction {
        place: place(entry)?,
        category: tag(entry, "tourism")
            .or_else(|| tag(entry, "historic"))
            .map(str::to_owned),
        opening_hours: tag(entry, "opening_hours").map(str::to_owned),
        description: tag(entry, "description").map(str::to_owned),
        wikidata_id: tag(entry, "wikidata").map(str::to_owned),
        ticket_price: None,
        visit_minutes: None,
    })
}

impl RestaurantSource for Overpass {
    fn id(&self) -> &str {
        "openstreetmap"
    }

    fn search<'a>(&'a self, request: &'a PlaceSearch) -> SourceFuture<'a, Page<Restaurant>> {
        Box::pin(async move {
            let items = self
                .search(request, &[RESTAURANTS])
                .await?
                .iter()
                .map(restaurant)
                .collect::<Result<_, _>>()?;
            Ok(Page {
                items,
                next_cursor: None,
            })
        })
    }

    fn details<'a>(&'a self, id: &'a SourceRef) -> SourceFuture<'a, Restaurant> {
        Box::pin(async move { restaurant(&self.details(id).await?) })
    }
}

impl AttractionSource for Overpass {
    fn id(&self) -> &str {
        "openstreetmap"
    }

    fn search<'a>(&'a self, request: &'a PlaceSearch) -> SourceFuture<'a, Page<Attraction>> {
        Box::pin(async move {
            let items = self
                .search(request, &[ATTRACTIONS, "[\"historic\"]"])
                .await?
                .iter()
                .map(attraction)
                .collect::<Result<_, _>>()?;
            Ok(Page {
                items,
                next_cursor: None,
            })
        })
    }

    fn details<'a>(&'a self, id: &'a SourceRef) -> SourceFuture<'a, Attraction> {
        Box::pin(async move { attraction(&self.details(id).await?) })
    }
}
