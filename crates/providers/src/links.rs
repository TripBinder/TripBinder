use tripbinder::{
    journey::{Coordinates, Mode},
    sources::{
        LodgingSearch, LodgingSearchLink, RouteRequest, RouteSearchLink, SourceError,
        TransportSearch, TransportSearchLink,
    },
};
use url::Url;

pub struct BookingCom;
pub struct Airbnb;
pub struct GoogleFlights;
pub struct GoogleMaps;
pub struct DeutscheBahn;

fn occupancy(request: &LodgingSearch) -> Result<(u32, usize), SourceError> {
    if request.destination.trim().is_empty()
        || request.check_in >= request.check_out
        || request.rooms.is_empty()
        || request.rooms.iter().any(|room| room.adults == 0)
    {
        return Err(SourceError::InvalidRequest(
            "destination, date range and room occupancy required".into(),
        ));
    }
    Ok((
        request
            .rooms
            .iter()
            .map(|room| u32::from(room.adults))
            .sum(),
        request
            .rooms
            .iter()
            .map(|room| room.children_ages.len())
            .sum(),
    ))
}

impl LodgingSearchLink for BookingCom {
    fn search_link(&self, request: &LodgingSearch) -> Result<String, SourceError> {
        let (adults, children) = occupancy(request)?;
        let mut url = Url::parse("https://www.booking.com/searchresults.html").expect("static URL");
        let mut query = url.query_pairs_mut();
        query
            .append_pair("ss", &request.destination)
            .append_pair("checkin", &request.check_in.to_string())
            .append_pair("checkout", &request.check_out.to_string())
            .append_pair("group_adults", &adults.to_string())
            .append_pair("group_children", &children.to_string())
            .append_pair("no_rooms", &request.rooms.len().to_string());
        for age in request.rooms.iter().flat_map(|room| &room.children_ages) {
            query.append_pair("age", &age.to_string());
        }
        if let Some(currency) = &request.currency {
            query.append_pair("selected_currency", currency);
        }
        drop(query);
        Ok(url.into())
    }
}

impl LodgingSearchLink for Airbnb {
    fn search_link(&self, request: &LodgingSearch) -> Result<String, SourceError> {
        let (adults, children) = occupancy(request)?;
        let mut url = Url::parse("https://www.airbnb.com/s/").expect("static URL");
        url.path_segments_mut()
            .expect("HTTPS URL")
            .pop_if_empty()
            .push(&request.destination)
            .push("homes");
        url.query_pairs_mut()
            .append_pair("checkin", &request.check_in.to_string())
            .append_pair("checkout", &request.check_out.to_string())
            .append_pair("adults", &adults.to_string())
            .append_pair("children", &children.to_string());
        Ok(url.into())
    }
}

fn validate_transport(request: &TransportSearch, mode: Mode) -> Result<(), SourceError> {
    if request.mode != mode {
        return Err(SourceError::Unsupported("transport mode"));
    }
    if request.origin.trim().is_empty()
        || request.destination.trim().is_empty()
        || request.passengers == 0
    {
        return Err(SourceError::InvalidRequest(
            "origin, destination and passengers required".into(),
        ));
    }
    Ok(())
}

impl TransportSearchLink for GoogleFlights {
    fn search_link(&self, request: &TransportSearch) -> Result<String, SourceError> {
        validate_transport(request, Mode::Flight)?;
        let mut url = Url::parse("https://www.google.com/travel/flights").expect("static URL");
        url.query_pairs_mut().append_pair(
            "q",
            &format!(
                "One-way flights from {} to {} on {} for {} passengers",
                request.origin, request.destination, request.departure_date, request.passengers,
            ),
        );
        Ok(url.into())
    }
}

impl TransportSearchLink for DeutscheBahn {
    fn search_link(&self, request: &TransportSearch) -> Result<String, SourceError> {
        validate_transport(request, Mode::Train)?;
        let mut url = Url::parse("https://www.bahn.de/buchung/fahrplan/suche").expect("static URL");
        let fragment = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("sts", "true")
            .append_pair("so", &request.origin)
            .append_pair("zo", &request.destination)
            .append_pair("d", &request.departure_date.to_string())
            .finish();
        url.set_fragment(Some(&fragment));
        Ok(url.into())
    }
}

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
