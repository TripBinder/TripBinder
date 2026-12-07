//! Google Maps adapter for TripBinder.

#[cfg(feature = "routes")]
mod routes;
#[cfg(feature = "routes")]
pub use routes::GoogleRoutes;

use tripbinder::{
    journey::{Coordinates, Mode},
    sources::{RouteRequest, RouteSearchLink, SourceError},
};
use url::Url;

pub struct GoogleMaps;

impl RouteSearchLink for GoogleMaps {
    fn route_link(&self, request: &RouteRequest) -> Result<String, SourceError> {
        let mode = match request.mode {
            Mode::Drive => "driving",
            Mode::Walk => "walking",
            Mode::Bicycle => "bicycling",
            Mode::Transit | Mode::Train => "transit",
            Mode::Flight => return Err(SourceError::Unsupported("flight directions")),
        };
        let coordinate = |point: Coordinates| format!("{},{}", point.latitude, point.longitude);
        if !std::iter::once(&request.origin)
            .chain(&request.waypoints)
            .chain(std::iter::once(&request.destination))
            .all(|point| point.is_valid())
            || request.waypoints.len() > 3
        {
            return Err(SourceError::InvalidRequest(
                "invalid coordinates or more than three waypoints".into(),
            ));
        }
        let mut url = Url::parse("https://www.google.com/maps/dir/").expect("static URL");
        let mut params = url.query_pairs_mut();
        params
            .append_pair("api", "1")
            .append_pair("origin", &coordinate(request.origin))
            .append_pair("destination", &coordinate(request.destination))
            .append_pair("travelmode", mode);
        if !request.waypoints.is_empty() {
            params.append_pair(
                "waypoints",
                &request
                    .waypoints
                    .iter()
                    .copied()
                    .map(coordinate)
                    .collect::<Vec<_>>()
                    .join("|"),
            );
        }
        drop(params);
        Ok(url.into())
    }
}
