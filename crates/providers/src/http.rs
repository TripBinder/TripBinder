use reqwest::{RequestBuilder, StatusCode};
use serde_json::Value;
#[cfg(any(
    feature = "osrm",
    feature = "overpass",
    feature = "google-maps",
    feature = "google-places"
))]
use tripbinder::journey::Coordinates;
use tripbinder::sources::SourceError;
#[cfg(any(feature = "osrm", feature = "overpass", feature = "wikidata"))]
use url::Url;

#[cfg(any(
    feature = "overpass",
    feature = "wikidata",
    feature = "google-maps",
    feature = "google-places"
))]
pub(crate) async fn json(request: RequestBuilder) -> Result<Value, SourceError> {
    json_response(request, false).await
}

#[cfg(feature = "osrm")]
pub(crate) async fn json_with_bad_request(request: RequestBuilder) -> Result<Value, SourceError> {
    json_response(request, true).await
}

async fn json_response(
    request: RequestBuilder,
    include_bad_request: bool,
) -> Result<Value, SourceError> {
    let response = request.send().await.map_err(|error| {
        if error.is_timeout() {
            SourceError::Timeout
        } else {
            SourceError::Upstream("request failed".into())
        }
    })?;
    match response.status() {
        status
            if status.is_success()
                || (include_bad_request && status == StatusCode::BAD_REQUEST) =>
        {
            response.json().await.map_err(|error| {
                if error.is_timeout() {
                    SourceError::Timeout
                } else {
                    SourceError::Upstream("invalid provider JSON".into())
                }
            })
        }
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(SourceError::Unauthorized),
        StatusCode::NOT_FOUND => Err(SourceError::NotFound),
        StatusCode::TOO_MANY_REQUESTS => Err(SourceError::RateLimited {
            retry_after_seconds: response
                .headers()
                .get("retry-after")
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse().ok()),
        }),
        status => Err(SourceError::Upstream(format!("HTTP {status}"))),
    }
}

#[cfg(any(
    feature = "osrm",
    feature = "overpass",
    feature = "google-maps",
    feature = "google-places"
))]
pub(crate) fn coordinates<'a>(
    points: impl IntoIterator<Item = &'a Coordinates>,
) -> Result<(), SourceError> {
    if points.into_iter().all(|point| point.is_valid()) {
        Ok(())
    } else {
        Err(SourceError::InvalidRequest("invalid coordinates".into()))
    }
}

#[cfg(any(feature = "osrm", feature = "overpass", feature = "wikidata"))]
pub(crate) fn endpoint(value: &str) -> Result<Url, SourceError> {
    let url =
        Url::parse(value).map_err(|_| SourceError::InvalidRequest("invalid endpoint".into()))?;
    if !matches!(url.scheme(), "https" | "http") || url.host().is_none() {
        return Err(SourceError::InvalidRequest(
            "expected an HTTP(S) endpoint".into(),
        ));
    }
    Ok(url)
}

pub(crate) fn malformed() -> SourceError {
    SourceError::Upstream("unexpected provider response".into())
}
