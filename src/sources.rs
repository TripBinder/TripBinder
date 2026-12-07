//! Provider contracts. Provider configuration is kept outside the itinerary.

use chrono::{DateTime, FixedOffset, NaiveDate};
use serde::{Deserialize, Serialize};
use std::{future::Future, pin::Pin};
use thiserror::Error;

use crate::journey::{Coordinates, Mode, Money, Place, RouteLeg, SourceRef, Timing};

pub type SourceFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, SourceError>> + Send + 'a>>;

#[derive(Debug, Error)]
pub enum SourceError {
    #[error("invalid request: {0}")]
    InvalidRequest(String),
    #[error("unsupported capability: {0}")]
    Unsupported(&'static str),
    #[error("provider rejected authentication")]
    Unauthorized,
    #[error("provider rate limit, retry after {retry_after_seconds:?} seconds")]
    RateLimited { retry_after_seconds: Option<u64> },
    #[error("provider request timed out")]
    Timeout,
    #[error("provider failure: {0}")]
    Upstream(String),
    #[error("record not found")]
    NotFound,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Page<T> {
    pub items: Vec<T>,
    /// Opaque cursor that belongs to the provider and the original request.
    pub next_cursor: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RoomGuests {
    pub adults: u16,
    pub children_ages: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct LodgingSearch {
    pub destination: String,
    pub center: Option<Coordinates>,
    pub check_in: NaiveDate,
    pub check_out: NaiveDate,
    pub rooms: Vec<RoomGuests>,
    pub currency: Option<String>,
    pub maximum_price: Option<Money>,
    pub cursor: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LodgingOffer {
    pub place: Place,
    pub quotes: Vec<Quote>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QuoteRequest {
    pub quote_id: SourceRef,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Quote {
    pub id: SourceRef,
    pub total: Money,
    pub available: Option<bool>,
    pub taxes_included: Option<bool>,
    pub cancellation_terms: Option<String>,
    pub expires_at: Option<DateTime<FixedOffset>>,
    pub booking_url: Option<String>,
}

pub trait LodgingSource: Send + Sync {
    fn id(&self) -> &str;
    fn supports_quote_refresh(&self) -> bool;
    fn search<'a>(&'a self, request: &'a LodgingSearch) -> SourceFuture<'a, Page<LodgingOffer>>;
    fn refresh_quote<'a>(&'a self, request: &'a QuoteRequest) -> SourceFuture<'a, Quote>;
}

pub trait LodgingSearchLink: Send + Sync {
    fn booking_source_id(&self) -> &str {
        "lodging"
    }

    fn search_link(&self, request: &LodgingSearch) -> Result<String, SourceError>;
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlaceSearch {
    pub center: Coordinates,
    pub radius_meters: u32,
    pub keyword: Option<String>,
    /// Provider category, such as restaurant cuisine or attraction type.
    pub category: Option<String>,
    pub at: Option<DateTime<FixedOffset>>,
    pub limit: u16,
    pub cursor: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Restaurant {
    pub place: Place,
    pub cuisines: Vec<String>,
    /// Provider-supplied opening hours. None means unknown.
    pub opening_hours: Option<String>,
    pub rating: Option<f32>,
    pub price_level: Option<u8>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Attraction {
    pub place: Place,
    pub category: Option<String>,
    pub opening_hours: Option<String>,
    pub description: Option<String>,
    pub wikidata_id: Option<String>,
    pub ticket_price: Option<Money>,
    pub visit_minutes: Option<u32>,
}

pub trait RestaurantSource: Send + Sync {
    fn id(&self) -> &str;
    fn search<'a>(&'a self, request: &'a PlaceSearch) -> SourceFuture<'a, Page<Restaurant>>;
    fn details<'a>(&'a self, id: &'a SourceRef) -> SourceFuture<'a, Restaurant>;
}

pub trait AttractionSource: Send + Sync {
    fn id(&self) -> &str;
    fn search<'a>(&'a self, request: &'a PlaceSearch) -> SourceFuture<'a, Page<Attraction>>;
    fn details<'a>(&'a self, id: &'a SourceRef) -> SourceFuture<'a, Attraction>;
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RouteRequest {
    pub origin: Coordinates,
    pub destination: Coordinates,
    pub waypoints: Vec<Coordinates>,
    pub mode: Mode,
    pub departure: Option<DateTime<FixedOffset>>,
    pub alternatives: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Route {
    pub provider: String,
    pub legs: Vec<TravelMetric>,
    pub geometry: Option<RouteGeometry>,
}

impl Route {
    /// Turns a route result into an itinerary leg while preserving its geometry.
    pub fn into_leg(
        self,
        origin: Place,
        destination: Place,
        mode: Mode,
    ) -> Result<RouteLeg, SourceError> {
        let total = self
            .legs
            .iter()
            .try_fold(
                TravelMetric {
                    seconds: 0,
                    meters: 0,
                },
                |total, leg| {
                    Some(TravelMetric {
                        seconds: total.seconds.checked_add(leg.seconds)?,
                        meters: total.meters.checked_add(leg.meters)?,
                    })
                },
            )
            .ok_or_else(|| SourceError::Upstream("route totals overflow".into()))?;
        Ok(RouteLeg {
            mode,
            origin,
            destination,
            service_number: None,
            source: Some(SourceRef {
                provider: self.provider,
                external_id: String::new(),
            }),
            estimated_seconds: Some(total.seconds),
            distance_meters: Some(total.meters),
            geometry: self.geometry,
            booking_url: None,
            passengers: 1,
            minimum_connection_minutes: None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "format", content = "value", rename_all = "snake_case")]
pub enum RouteGeometry {
    Coordinates(Vec<Coordinates>),
    EncodedPolyline(String),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TravelMetric {
    pub seconds: u64,
    pub meters: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MatrixRequest {
    pub origins: Vec<Coordinates>,
    pub destinations: Vec<Coordinates>,
    pub mode: Mode,
    pub departure: Option<DateTime<FixedOffset>>,
}

/// Rows contain origins, columns contain destinations. None is unreachable.
pub type TravelMatrix = Vec<Vec<Option<TravelMetric>>>;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoutingCapabilities {
    pub modes: Vec<Mode>,
    pub departure_time: bool,
    pub max_matrix_elements: Option<usize>,
}

pub trait RoutingSource: Send + Sync {
    fn id(&self) -> &str;
    fn capabilities(&self) -> RoutingCapabilities;
    fn route<'a>(&'a self, request: &'a RouteRequest) -> SourceFuture<'a, Vec<Route>>;
    fn matrix<'a>(&'a self, request: &'a MatrixRequest) -> SourceFuture<'a, TravelMatrix>;
}

pub trait RouteSearchLink: Send + Sync {
    fn route_link(&self, request: &RouteRequest) -> Result<String, SourceError>;
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TransportSearch {
    pub mode: Mode,
    pub origin: String,
    pub destination: String,
    pub departure_date: NaiveDate,
    pub passengers: u16,
    pub cursor: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScheduledLeg {
    pub leg: RouteLeg,
    pub timing: Timing,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScheduledJourney {
    pub legs: Vec<ScheduledLeg>,
    pub offer: Option<Quote>,
}

pub trait ScheduledTransportSource: Send + Sync {
    fn id(&self) -> &str;
    fn search<'a>(
        &'a self,
        request: &'a TransportSearch,
    ) -> SourceFuture<'a, Page<ScheduledJourney>>;
}

pub trait TransportSearchLink: Send + Sync {
    fn booking_source_id(&self) -> &str {
        "transport"
    }

    fn search_link(&self, request: &TransportSearch) -> Result<String, SourceError>;
}
