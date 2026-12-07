use reqwest::Client;
use serde_json::{json as object, Map, Value};
use tripbinder::{
    journey::{Coordinates, Mode},
    sources::{
        MatrixRequest, Route, RouteGeometry, RouteRequest, RoutingCapabilities, RoutingSource,
        SourceError, SourceFuture, TravelMatrix, TravelMetric,
    },
};

use tripbinder_provider_support::http::{coordinates, json, malformed};

pub struct GoogleRoutes {
    client: Client,
    api_key: String,
}

impl GoogleRoutes {
    pub fn new(client: Client, api_key: String) -> Self {
        Self { client, api_key }
    }

    async fn post(&self, method: &str, fields: &str, body: Value) -> Result<Value, SourceError> {
        if self.api_key.is_empty() {
            return Err(SourceError::Unauthorized);
        }
        json(
            self.client
                .post(format!(
                    "https://routes.googleapis.com/directions/v2:{method}"
                ))
                .header("X-Goog-Api-Key", &self.api_key)
                .header("X-Goog-FieldMask", fields)
                .json(&body),
        )
        .await
    }
}

fn mode(mode: Mode) -> Result<&'static str, SourceError> {
    match mode {
        Mode::Drive => Ok("DRIVE"),
        Mode::Walk => Ok("WALK"),
        Mode::Bicycle => Ok("BICYCLE"),
        Mode::Transit => Ok("TRANSIT"),
        _ => Err(SourceError::Unsupported("Google Routes travel mode")),
    }
}

fn waypoint(point: Coordinates) -> Value {
    object!({"location": {"latLng": {"latitude": point.latitude, "longitude": point.longitude}}})
}

fn metric(value: &Value) -> Result<TravelMetric, SourceError> {
    let seconds = value["duration"]
        .as_str()
        .and_then(|duration| duration.strip_suffix('s'))
        .and_then(|duration| duration.parse::<f64>().ok())
        .filter(|&seconds| seconds >= 0.0 && seconds < u64::MAX as f64)
        .ok_or_else(malformed)?
        .ceil() as u64;
    // Google omits default-valued fields.
    let meters = value
        .get("distanceMeters")
        .map_or(Some(0), Value::as_u64)
        .ok_or_else(malformed)?;
    Ok(TravelMetric { seconds, meters })
}

fn set_departure(
    body: &mut Map<String, Value>,
    mode: Mode,
    departure: Option<String>,
) -> Result<(), SourceError> {
    if let Some(departure) = departure {
        match mode {
            Mode::Drive => {
                body.insert("routingPreference".into(), object!("TRAFFIC_AWARE"));
            }
            Mode::Transit => {}
            _ => {
                return Err(SourceError::Unsupported(
                    "departure time for walking or cycling",
                ))
            }
        }
        body.insert("departureTime".into(), object!(departure));
    }
    Ok(())
}

impl RoutingSource for GoogleRoutes {
    fn id(&self) -> &str {
        "google-maps"
    }

    fn capabilities(&self) -> RoutingCapabilities {
        RoutingCapabilities {
            modes: vec![Mode::Drive, Mode::Walk, Mode::Bicycle, Mode::Transit],
            departure_time: true,
            max_matrix_elements: Some(625),
        }
    }

    fn route<'a>(&'a self, request: &'a RouteRequest) -> SourceFuture<'a, Vec<Route>> {
        Box::pin(async move {
            coordinates(
                std::iter::once(&request.origin)
                    .chain(&request.waypoints)
                    .chain(std::iter::once(&request.destination)),
            )?;
            if !request.waypoints.is_empty()
                && (request.mode == Mode::Transit || request.alternatives)
            {
                return Err(SourceError::Unsupported(
                    "intermediate waypoints on transit or alternative routes",
                ));
            }
            if request.waypoints.len() > 25 {
                return Err(SourceError::InvalidRequest("more than 25 waypoints".into()));
            }
            let mut body = Map::new();
            body.insert("origin".into(), waypoint(request.origin));
            body.insert("destination".into(), waypoint(request.destination));
            body.insert("travelMode".into(), object!(mode(request.mode)?));
            body.insert(
                "computeAlternativeRoutes".into(),
                object!(request.alternatives),
            );
            if !request.waypoints.is_empty() {
                body.insert(
                    "intermediates".into(),
                    object!(request
                        .waypoints
                        .iter()
                        .copied()
                        .map(waypoint)
                        .collect::<Vec<_>>()),
                );
            }
            set_departure(
                &mut body,
                request.mode,
                request
                    .departure
                    .map(|date| date.with_timezone(&chrono::Utc).to_rfc3339()),
            )?;
            let data = self.post("computeRoutes", "routes.legs.duration,routes.legs.distanceMeters,routes.polyline.encodedPolyline", body.into()).await?;
            let Some(routes) = data.get("routes") else {
                return Ok(Vec::new());
            };
            routes
                .as_array()
                .ok_or_else(malformed)?
                .iter()
                .map(|route| {
                    let legs = route["legs"]
                        .as_array()
                        .ok_or_else(malformed)?
                        .iter()
                        .map(metric)
                        .collect::<Result<_, _>>()?;
                    let geometry = route["polyline"]["encodedPolyline"]
                        .as_str()
                        .map(|value| RouteGeometry::EncodedPolyline(value.into()));
                    Ok(Route {
                        provider: self.id().into(),
                        legs,
                        geometry,
                    })
                })
                .collect()
        })
    }

    fn matrix<'a>(&'a self, request: &'a MatrixRequest) -> SourceFuture<'a, TravelMatrix> {
        Box::pin(async move {
            coordinates(request.origins.iter().chain(&request.destinations))?;
            let rows = request.origins.len();
            let columns = request.destinations.len();
            let max = if request.mode == Mode::Transit {
                100
            } else {
                625
            };
            if rows == 0 || columns == 0 || rows.saturating_mul(columns) > max {
                return Err(SourceError::InvalidRequest(
                    "invalid Google matrix dimensions".into(),
                ));
            }
            let waypoints = |points: &[Coordinates]| {
                points
                    .iter()
                    .map(|point| object!({"waypoint": waypoint(*point)}))
                    .collect::<Vec<_>>()
            };
            let mut body = Map::new();
            body.insert("origins".into(), object!(waypoints(&request.origins)));
            body.insert(
                "destinations".into(),
                object!(waypoints(&request.destinations)),
            );
            body.insert("travelMode".into(), object!(mode(request.mode)?));
            set_departure(
                &mut body,
                request.mode,
                request
                    .departure
                    .map(|date| date.with_timezone(&chrono::Utc).to_rfc3339()),
            )?;
            let data = self
                .post(
                    "computeRouteMatrix",
                    "originIndex,destinationIndex,status,condition,duration,distanceMeters",
                    body.into(),
                )
                .await?;
            let cells = data
                .as_array()
                .filter(|cells| cells.len() == rows * columns)
                .ok_or_else(malformed)?;
            let mut result = vec![vec![None; columns]; rows];
            let mut seen = vec![vec![false; columns]; rows];
            for cell in cells {
                let index = |key: &str| {
                    cell.get(key)
                        .map_or(Some(0), Value::as_u64)
                        .and_then(|value| usize::try_from(value).ok())
                        .ok_or_else(malformed)
                };
                let (row, column) = (index("originIndex")?, index("destinationIndex")?);
                if row >= rows || column >= columns || seen[row][column] {
                    return Err(malformed());
                }
                seen[row][column] = true;
                match cell["condition"].as_str() {
                    Some("ROUTE_EXISTS") if cell["status"]["code"].as_i64().unwrap_or(0) == 0 => {
                        result[row][column] = Some(metric(cell)?)
                    }
                    Some("ROUTE_NOT_FOUND") => {}
                    _ => {
                        return Err(SourceError::Upstream(format!(
                            "Google matrix element {row},{column} failed"
                        )))
                    }
                }
            }
            Ok(result)
        })
    }
}
