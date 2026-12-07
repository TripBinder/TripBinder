//! Airbnb adapter for TripBinder.

use tripbinder::sources::{LodgingSearch, LodgingSearchLink, SourceError};
use tripbinder_provider_support::occupancy;
use url::Url;

pub struct Airbnb;

impl LodgingSearchLink for Airbnb {
    fn booking_source_id(&self) -> &str {
        "airbnb"
    }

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
