use reqwest::Client;
use tripbinder::sources::{Attraction, SourceError};
use url::Url;

use tripbinder_provider_support::http::{endpoint, json, malformed};

pub struct Wikidata {
    client: Client,
    endpoint: Url,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AttractionMetadata {
    pub label: Option<String>,
    pub description: Option<String>,
    pub official_url: Option<String>,
    pub wikipedia_url: Option<String>,
}

impl Wikidata {
    pub fn new(client: Client) -> Result<Self, SourceError> {
        Ok(Self {
            client,
            endpoint: endpoint("https://www.wikidata.org/w/api.php")?,
        })
    }

    pub async fn lookup(
        &self,
        id: &str,
        language: &str,
    ) -> Result<AttractionMetadata, SourceError> {
        if !id
            .strip_prefix('Q')
            .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
            || language.is_empty()
            || !language
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b == b'-')
        {
            return Err(SourceError::InvalidRequest(
                "invalid Wikidata ID or language".into(),
            ));
        }
        let data = json(self.client.get(self.endpoint.clone()).query(&[
            ("action", "wbgetentities"),
            ("ids", id),
            ("format", "json"),
            ("props", "labels|descriptions|claims|sitelinks/urls"),
            ("languages", language),
        ]))
        .await?;
        let entity = data["entities"].get(id).ok_or_else(malformed)?;
        if entity.get("missing").is_some() {
            return Err(SourceError::NotFound);
        }
        Ok(AttractionMetadata {
            label: entity["labels"][language]["value"]
                .as_str()
                .map(str::to_owned),
            description: entity["descriptions"][language]["value"]
                .as_str()
                .map(str::to_owned),
            official_url: entity["claims"]["P856"]
                .as_array()
                .and_then(|claims| {
                    claims
                        .iter()
                        .filter(|claim| claim["rank"] != "deprecated")
                        .find_map(|claim| claim["mainsnak"]["datavalue"]["value"].as_str())
                })
                .map(str::to_owned),
            wikipedia_url: entity["sitelinks"][format!("{}wiki", language.replace('-', "_"))]
                ["url"]
                .as_str()
                .map(str::to_owned),
        })
    }

    pub async fn enrich(
        &self,
        attraction: &mut Attraction,
        language: &str,
    ) -> Result<Option<AttractionMetadata>, SourceError> {
        let Some(id) = attraction.wikidata_id.as_deref() else {
            return Ok(None);
        };
        let metadata = self.lookup(id, language).await?;
        if attraction.description.is_none() {
            attraction.description.clone_from(&metadata.description);
        }
        if metadata.official_url.is_some() {
            attraction.place.url.clone_from(&metadata.official_url);
        }
        Ok(Some(metadata))
    }
}
