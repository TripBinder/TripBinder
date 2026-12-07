use std::{env, time::Duration};

use chrono::{DateTime, FixedOffset};
use reqwest::{redirect::Policy, Client};
use rmcp::model::CallToolResult;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use tripbinder::{
    journey::{Coordinates, Mode, Place, RouteLeg},
    sources::{Route, RouteRequest, RoutingSource, SourceError},
};
use tripbinder_google_maps::GoogleRoutes;
use tripbinder_osrm::Osrm;

#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum Provider {
    /// Google Routes API. Driving with a departure time uses traffic-aware routing.
    GoogleMaps,
    /// Operator-configured OSRM instance. Driving directions without live traffic.
    Osrm,
}

impl Provider {
    fn name(self) -> &'static str {
        match self {
            Self::GoogleMaps => "google_maps",
            Self::Osrm => "osrm",
        }
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct QueryRoute {
    provider: Provider,
    request: RouteRequest,
}

#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum CalculatedMode {
    Drive,
    Walk,
    Bicycle,
    Transit,
}

impl From<CalculatedMode> for Mode {
    fn from(mode: CalculatedMode) -> Self {
        match mode {
            CalculatedMode::Drive => Self::Drive,
            CalculatedMode::Walk => Self::Walk,
            CalculatedMode::Bicycle => Self::Bicycle,
            CalculatedMode::Transit => Self::Transit,
        }
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct CalculateRoute {
    /// Existing trip JSON path relative to the server's trip root.
    pub path: String,
    /// Optional version from the previous read or save.
    pub expected_version: Option<String>,
    /// Stable event ID. Use the same ID to refresh an existing road/transit event.
    pub id: String,
    pub provider: Provider,
    mode: CalculatedMode,
    /// Starting place; coordinates are required.
    pub origin: Place,
    /// Destination; coordinates are required.
    pub destination: Place,
    #[serde(default)]
    pub waypoints: Vec<Coordinates>,
    /// Departure with its local UTC offset. Arrival time is calculated by the server.
    pub start: DateTime<FixedOffset>,
    /// Destination UTC offset in seconds. Defaults to the departure offset.
    pub arrival_offset_seconds: Option<i32>,
}

#[derive(Clone)]
pub(super) struct Routing {
    client: Client,
    google_key: Option<String>,
    osrm_url: Option<String>,
}

pub(super) enum RoutingError {
    Unconfigured(&'static str),
    Provider(SourceError),
    NoRoute,
}

impl RoutingError {
    pub(super) fn result(self, provider: Provider) -> CallToolResult {
        let (code, message) = match self {
            Self::Unconfigured(setting) => (
                "provider_not_configured",
                format!("Configure {setting} in the MCP server environment."),
            ),
            Self::Provider(error) => ("routing_failed", error.to_string()),
            Self::NoRoute => ("route_not_found", "The provider found no route.".into()),
        };
        CallToolResult::structured_error(
            json!({"code":code,"provider":provider.name(),"message":message}),
        )
    }
}

impl From<SourceError> for RoutingError {
    fn from(error: SourceError) -> Self {
        Self::Provider(error)
    }
}

impl Routing {
    pub(super) fn from_env() -> Result<Self, reqwest::Error> {
        let client = Client::builder()
            .timeout(Duration::from_secs(20))
            .redirect(Policy::none())
            .build()?;
        let setting = |key| env::var(key).ok().filter(|value| !value.trim().is_empty());
        Ok(Self {
            client,
            google_key: setting("TRIPBINDER_GOOGLE_ROUTES_API_KEY"),
            osrm_url: setting("TRIPBINDER_OSRM_URL"),
        })
    }

    async fn fetch(
        &self,
        provider: Provider,
        request: &RouteRequest,
    ) -> Result<Vec<Route>, RoutingError> {
        Ok(match provider {
            Provider::GoogleMaps => {
                let key = self.google_key.as_ref().ok_or(RoutingError::Unconfigured(
                    "TRIPBINDER_GOOGLE_ROUTES_API_KEY",
                ))?;
                GoogleRoutes::new(self.client.clone(), key.clone())
                    .route(request)
                    .await?
            }
            Provider::Osrm => {
                let url = self
                    .osrm_url
                    .as_ref()
                    .ok_or(RoutingError::Unconfigured("TRIPBINDER_OSRM_URL"))?;
                Osrm::new(self.client.clone(), url, 625)?
                    .route(request)
                    .await?
            }
        })
    }

    pub(super) async fn route(&self, args: QueryRoute) -> CallToolResult {
        match self.fetch(args.provider, &args.request).await {
            Ok(routes) => CallToolResult::structured(json!({
                "provider": args.provider.name(),
                "traffic_aware": matches!(args.provider, Provider::GoogleMaps) && args.request.mode == Mode::Drive && args.request.departure.is_some(),
                "routes": routes,
            })),
            Err(error) => error.result(args.provider),
        }
    }

    pub(super) async fn calculate(&self, args: &CalculateRoute) -> Result<RouteLeg, RoutingError> {
        let mode = Mode::from(args.mode);
        let departure = match (args.provider, mode) {
            (Provider::GoogleMaps, Mode::Drive | Mode::Transit) => Some(args.start),
            _ => None,
        };
        let request = RouteRequest {
            origin: args.origin.coordinates.ok_or_else(|| {
                SourceError::InvalidRequest("origin coordinates are required".into())
            })?,
            destination: args.destination.coordinates.ok_or_else(|| {
                SourceError::InvalidRequest("destination coordinates are required".into())
            })?,
            waypoints: args.waypoints.clone(),
            mode,
            departure,
            alternatives: false,
        };
        let route = self
            .fetch(args.provider, &request)
            .await?
            .into_iter()
            .next()
            .ok_or(RoutingError::NoRoute)?;
        Ok(route.into_leg(args.origin.clone(), args.destination.clone(), mode)?)
    }
}
