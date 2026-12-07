//! Compatibility re-exports for the standalone TripBinder provider crates.

#[cfg(feature = "google-maps")]
pub mod google_maps {
    pub use tripbinder_google_maps::GoogleRoutes;
}

#[cfg(feature = "osrm")]
pub mod osrm {
    pub use tripbinder_osrm::*;
}

#[cfg(feature = "overpass")]
pub mod overpass {
    pub use tripbinder_overpass::*;
}

#[cfg(feature = "wikidata")]
pub mod wikidata {
    pub use tripbinder_wikidata::*;
}

#[cfg(feature = "google-places")]
pub mod google_places {
    pub use tripbinder_google_places::*;
}

#[cfg(feature = "links")]
pub mod links {
    pub use tripbinder_airbnb::Airbnb;
    pub use tripbinder_booking::BookingCom;
    pub use tripbinder_deutsche_bahn::DeutscheBahn;
    pub use tripbinder_google_flights::GoogleFlights;
    pub use tripbinder_google_maps::GoogleMaps;
}
