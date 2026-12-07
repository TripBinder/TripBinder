//! Optional adapters for tripbinder source traits.

#[cfg(feature = "google-maps")]
pub mod google_maps;
#[cfg(feature = "google-places")]
pub mod google_places;
#[cfg(any(
    feature = "osrm",
    feature = "overpass",
    feature = "wikidata",
    feature = "google-maps",
    feature = "google-places"
))]
mod http;
#[cfg(feature = "links")]
pub mod links;
#[cfg(feature = "osrm")]
pub mod osrm;
#[cfg(feature = "overpass")]
pub mod overpass;
#[cfg(feature = "wikidata")]
pub mod wikidata;
