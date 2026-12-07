//! Google Flights adapter for TripBinder.

use tripbinder::{
    journey::Mode,
    sources::{SourceError, TransportSearch, TransportSearchLink},
};
use tripbinder_provider_support::validate_transport;
use url::Url;

pub struct GoogleFlights;

impl TransportSearchLink for GoogleFlights {
    fn booking_source_id(&self) -> &str {
        "google_flights"
    }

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
