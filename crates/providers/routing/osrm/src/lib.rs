use reqwest::Client;
use serde_json::Value;
use tripbinder::{
    journey::{Coordinates, Mode},
    sources::{
        MatrixRequest, Route, RouteGeometry, RouteRequest, RoutingCapabilities, RoutingSource,
        SourceError, SourceFuture, TravelMatrix, TravelMetric,
    },
};
use url::Url;

use tripbinder_provider_support::http::{coordinates, endpoint, json_with_bad_request, malformed};

pub struct Osrm {
    client: Client,
    base: Url,
    max_matrix_elements: usize,
}

impl Osrm {
    pub fn new(
        client: Client,
        base: &str,
        max_matrix_elements: usize,
    ) -> Result<Self, SourceError> {
        let base = endpoint(base)?;
        Ok(Self {
            client,
            base,
            max_matrix_elements,
        })
    }

    fn path(&self, service: &str, points: &[Coordinates]) -> Url {
        let mut url = self.base.clone();
        let joined = points
            .iter()
            .map(|point| format!("{},{}", point.longitude, point.latitude))
            .collect::<Vec<_>>()
            .join(";");
        url.path_segments_mut()
            .expect("HTTP URL")
            .pop_if_empty()
            .extend([service, "v1", "driving", &joined]);
        url
    }
}

fn metric(seconds: &Value, meters: &Value) -> Result<TravelMetric, SourceError> {
    let quantity = |value: &Value| {
        value
            .as_f64()
            .filter(|&n| n >= 0.0 && n < u64::MAX as f64)
            .map(|n| n.round() as u64)
            .ok_or_else(malformed)
    };
    Ok(TravelMetric {
        seconds: quantity(seconds)?,
        meters: quantity(meters)?,
    })
}

fn check_mode(mode: Mode, has_departure: bool) -> Result<(), SourceError> {
    if mode != Mode::Drive {
        return Err(SourceError::Unsupported("OSRM driving profile"));
    }
    if has_departure {
        return Err(SourceError::Unsupported("departure-dependent routing"));
    }
    Ok(())
}

impl RoutingSource for Osrm {
    fn id(&self) -> &str {
        "osrm"
    }

    fn capabilities(&self) -> RoutingCapabilities {
        RoutingCapabilities {
            modes: vec![Mode::Drive],
            departure_time: false,
            max_matrix_elements: Some(self.max_matrix_elements),
        }
    }

    fn route<'a>(&'a self, request: &'a RouteRequest) -> SourceFuture<'a, Vec<Route>> {
        Box::pin(async move {
            check_mode(request.mode, request.departure.is_some())?;
            let points = std::iter::once(request.origin)
                .chain(request.waypoints.iter().copied())
                .chain(std::iter::once(request.destination))
                .collect::<Vec<_>>();
            coordinates(&points)?;
            let response =
                json_with_bad_request(self.client.get(self.path("route", &points)).query(&[
                    ("overview", "full"),
                    ("geometries", "geojson"),
                    (
                        "alternatives",
                        if request.alternatives {
                            "true"
                        } else {
                            "false"
                        },
                    ),
                ]))
                .await?;
            match response["code"].as_str() {
                Some("NoRoute" | "NoSegment") => return Ok(Vec::new()),
                Some("Ok") => {}
                _ => return Err(malformed()),
            }
            response["routes"]
                .as_array()
                .ok_or_else(malformed)?
                .iter()
                .map(|route| {
                    let legs = route["legs"]
                        .as_array()
                        .ok_or_else(malformed)?
                        .iter()
                        .map(|leg| metric(&leg["duration"], &leg["distance"]))
                        .collect::<Result<_, _>>()?;
                    let geometry = route["geometry"]["coordinates"]
                        .as_array()
                        .ok_or_else(malformed)?
                        .iter()
                        .map(|point| {
                            Ok(Coordinates {
                                longitude: point[0].as_f64().ok_or_else(malformed)?,
                                latitude: point[1].as_f64().ok_or_else(malformed)?,
                            })
                        })
                        .collect::<Result<_, SourceError>>()?;
                    Ok(Route {
                        provider: self.id().into(),
                        legs,
                        geometry: Some(RouteGeometry::Coordinates(geometry)),
                    })
                })
                .collect()
        })
    }

    fn matrix<'a>(&'a self, request: &'a MatrixRequest) -> SourceFuture<'a, TravelMatrix> {
        Box::pin(async move {
            check_mode(request.mode, request.departure.is_some())?;
            let rows = request.origins.len();
            let columns = request.destinations.len();
            if rows == 0 || columns == 0 || rows.saturating_mul(columns) > self.max_matrix_elements
            {
                return Err(SourceError::InvalidRequest(
                    "invalid OSRM matrix dimensions".into(),
                ));
            }
            let points = request
                .origins
                .iter()
                .chain(&request.destinations)
                .copied()
                .collect::<Vec<_>>();
            coordinates(&points)?;
            let indexes = |range: std::ops::Range<usize>| {
                range.map(|i| i.to_string()).collect::<Vec<_>>().join(";")
            };
            let response =
                json_with_bad_request(self.client.get(self.path("table", &points)).query(&[
                    ("annotations", "duration,distance"),
                    ("sources", &indexes(0..rows)),
                    ("destinations", &indexes(rows..rows + columns)),
                ]))
                .await?;
            match response["code"].as_str() {
                Some("NoTable") => return Ok(vec![vec![None; columns]; rows]),
                Some("Ok") => {}
                _ => return Err(malformed()),
            }
            if response["durations"]
                .as_array()
                .is_none_or(|data| data.len() != rows)
                || response["distances"]
                    .as_array()
                    .is_none_or(|data| data.len() != rows)
            {
                return Err(malformed());
            }
            (0..rows)
                .map(|row| {
                    let seconds = response["durations"][row]
                        .as_array()
                        .filter(|data| data.len() == columns)
                        .ok_or_else(malformed)?;
                    let meters = response["distances"][row]
                        .as_array()
                        .filter(|data| data.len() == columns)
                        .ok_or_else(malformed)?;
                    seconds
                        .iter()
                        .zip(meters)
                        .map(|(seconds, meters)| {
                            if seconds.is_null() && meters.is_null() {
                                Ok(None)
                            } else {
                                metric(seconds, meters).map(Some)
                            }
                        })
                        .collect()
                })
                .collect()
        })
    }
}
