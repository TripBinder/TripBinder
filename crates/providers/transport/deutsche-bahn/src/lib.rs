//! Deutsche Bahn adapter for TripBinder.

use tripbinder::{
    journey::Mode,
    sources::{SourceError, TransportSearch, TransportSearchLink},
};
use tripbinder_provider_support::validate_transport;
use url::Url;

pub struct DeutscheBahn;

impl TransportSearchLink for DeutscheBahn {
    fn booking_source_id(&self) -> &str {
        "deutsche_bahn"
    }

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
