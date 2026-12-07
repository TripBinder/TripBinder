use reqwest::{Client, RequestBuilder};
use serde_json::{json as object, Value};
use tripbinder::{
    journey::{Coordinates, Place, SourceRef},
    sources::{
        Attraction, AttractionSource, Page, PlaceSearch, Restaurant, RestaurantSource, SourceError,
        SourceFuture,
    },
};

use tripbinder_provider_support::http::{coordinates, json, malformed};

const BASE: &str = "https://places.googleapis.com/v1/places";
const FIELDS: &str =
    "id,displayName,location,websiteUri,googleMapsUri,regularOpeningHours,rating,priceLevel,primaryType,editorialSummary";

pub struct GooglePlaces {
    client: Client,
    api_key: String,
}

impl GooglePlaces {
    pub fn new(client: Client, api_key: String) -> Self {
        Self { client, api_key }
    }

    async fn request(&self, request: RequestBuilder, fields: &str) -> Result<Value, SourceError> {
        if self.api_key.is_empty() {
            return Err(SourceError::Unauthorized);
        }
        json(
            request
                .header("X-Goog-Api-Key", &self.api_key)
                .header("X-Goog-FieldMask", fields),
        )
        .await
    }

    async fn search(
        &self,
        query: &PlaceSearch,
        included_type: &str,
    ) -> Result<Page<Value>, SourceError> {
        coordinates([&query.center])?;
        if query.at.is_some() {
            return Err(SourceError::Unsupported(
                "opening-hours filtering at a future time",
            ));
        }
        if !(1..=50_000).contains(&query.radius_meters) || !(1..=20).contains(&query.limit) {
            return Err(SourceError::InvalidRequest(
                "radius must be 1–50000 meters and limit 1–20".into(),
            ));
        }
        let text = [query.keyword.as_deref(), query.category.as_deref()]
            .into_iter()
            .flatten()
            .chain([if included_type == "restaurant" {
                "restaurant"
            } else {
                "tourist attraction"
            }])
            .collect::<Vec<_>>()
            .join(" ");
        let mut body = object!({
            "textQuery": text,
            "includedType": included_type,
            "strictTypeFiltering": true,
            "pageSize": query.limit,
            "locationBias": {"circle": {
                "center": {"latitude": query.center.latitude, "longitude": query.center.longitude},
                "radius": query.radius_meters,
            }},
        });
        if let Some(cursor) = &query.cursor {
            body["pageToken"] = object!(cursor);
        }
        let fields = FIELDS
            .split(',')
            .map(|field| format!("places.{field}"))
            .chain(["nextPageToken".into()])
            .collect::<Vec<_>>()
            .join(",");
        let data = self
            .request(
                self.client.post(format!("{BASE}:searchText")).json(&body),
                &fields,
            )
            .await?;
        let items = data
            .get("places")
            .map_or_else(
                || Ok(Vec::new()),
                |places| places.as_array().cloned().ok_or_else(malformed),
            )?
            .into_iter()
            .filter(|item| {
                location(item).is_some_and(|point| {
                    let lat = ((point.latitude - query.center.latitude) / 2.0)
                        .to_radians()
                        .sin();
                    let lon = ((point.longitude - query.center.longitude) / 2.0)
                        .to_radians()
                        .sin();
                    let haversine = lat * lat
                        + query.center.latitude.to_radians().cos()
                            * point.latitude.to_radians().cos()
                            * lon
                            * lon;
                    12_742_000.0 * haversine.clamp(0.0, 1.0).sqrt().asin()
                        <= f64::from(query.radius_meters)
                })
            })
            .collect();
        Ok(Page {
            items,
            next_cursor: data["nextPageToken"].as_str().map(str::to_owned),
        })
    }

    async fn details(&self, id: &SourceRef) -> Result<Value, SourceError> {
        if id.provider != "google-places"
            || id.external_id.is_empty()
            || !id
                .external_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        {
            return Err(SourceError::InvalidRequest(
                "invalid Google Places ID".into(),
            ));
        }
        self.request(
            self.client.get(format!("{BASE}/{}", id.external_id)),
            FIELDS,
        )
        .await
    }
}

fn location(value: &Value) -> Option<Coordinates> {
    let coordinates = Coordinates {
        latitude: value["location"]["latitude"].as_f64()?,
        longitude: value["location"]["longitude"].as_f64()?,
    };
    coordinates.is_valid().then_some(coordinates)
}

fn place(value: &Value) -> Result<Place, SourceError> {
    Ok(Place {
        name: value["displayName"]["text"]
            .as_str()
            .ok_or_else(malformed)?
            .into(),
        coordinates: location(value),
        url: value["websiteUri"]
            .as_str()
            .or_else(|| value["googleMapsUri"].as_str())
            .map(str::to_owned),
        source: Some(SourceRef {
            provider: "google-places".into(),
            external_id: value["id"].as_str().ok_or_else(malformed)?.into(),
        }),
    })
}

fn opening_hours(value: &Value) -> Option<String> {
    let descriptions = value["regularOpeningHours"]["weekdayDescriptions"].as_array()?;
    (!descriptions.is_empty()).then(|| {
        descriptions
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("\n")
    })
}

fn restaurant(value: &Value) -> Result<Restaurant, SourceError> {
    let price_level = match value["priceLevel"].as_str() {
        Some("PRICE_LEVEL_FREE") => Some(0),
        Some("PRICE_LEVEL_INEXPENSIVE") => Some(1),
        Some("PRICE_LEVEL_MODERATE") => Some(2),
        Some("PRICE_LEVEL_EXPENSIVE") => Some(3),
        Some("PRICE_LEVEL_VERY_EXPENSIVE") => Some(4),
        _ => None,
    };
    Ok(Restaurant {
        place: place(value)?,
        cuisines: value["primaryType"]
            .as_str()
            .and_then(|kind| kind.strip_suffix("_restaurant"))
            .map_or_else(Vec::new, |kind| vec![kind.replace('_', " ")]),
        opening_hours: opening_hours(value),
        rating: value["rating"].as_f64().map(|rating| rating as f32),
        price_level,
    })
}

fn attraction(value: &Value) -> Result<Attraction, SourceError> {
    Ok(Attraction {
        place: place(value)?,
        category: value["primaryType"].as_str().map(str::to_owned),
        opening_hours: opening_hours(value),
        description: value["editorialSummary"]["text"]
            .as_str()
            .map(str::to_owned),
        wikidata_id: None,
        ticket_price: None,
        visit_minutes: None,
    })
}

impl RestaurantSource for GooglePlaces {
    fn id(&self) -> &str {
        "google-places"
    }

    fn search<'a>(&'a self, request: &'a PlaceSearch) -> SourceFuture<'a, Page<Restaurant>> {
        Box::pin(async move {
            let page = self.search(request, "restaurant").await?;
            Ok(Page {
                items: page
                    .items
                    .iter()
                    .map(restaurant)
                    .collect::<Result<_, _>>()?,
                next_cursor: page.next_cursor,
            })
        })
    }

    fn details<'a>(&'a self, id: &'a SourceRef) -> SourceFuture<'a, Restaurant> {
        Box::pin(async move { restaurant(&self.details(id).await?) })
    }
}

impl AttractionSource for GooglePlaces {
    fn id(&self) -> &str {
        "google-places"
    }

    fn search<'a>(&'a self, request: &'a PlaceSearch) -> SourceFuture<'a, Page<Attraction>> {
        Box::pin(async move {
            let page = self.search(request, "tourist_attraction").await?;
            Ok(Page {
                items: page
                    .items
                    .iter()
                    .map(attraction)
                    .collect::<Result<_, _>>()?,
                next_cursor: page.next_cursor,
            })
        })
    }

    fn details<'a>(&'a self, id: &'a SourceRef) -> SourceFuture<'a, Attraction> {
        Box::pin(async move { attraction(&self.details(id).await?) })
    }
}
