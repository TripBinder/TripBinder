//! Booking.com adapter for TripBinder.

use tripbinder::sources::{LodgingSearch, LodgingSearchLink, SourceError};
use tripbinder_provider_support::occupancy;
use url::Url;

pub struct BookingCom;

impl LodgingSearchLink for BookingCom {
    fn booking_source_id(&self) -> &str {
        "booking"
    }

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
