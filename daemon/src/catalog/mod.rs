use std::{
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use reqwest::{Client, Method, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;
use tokio::sync::Mutex;

use crate::{
    config::{SpotifyConfig, expand_home},
    intent::TrackQuery,
};

const USER_AGENT: &str = "voicemusicd/0.1 (local desktop assistant)";
const TOKEN_URL: &str = "https://accounts.spotify.com/api/token";
const API_URL: &str = "https://api.spotify.com/v1";

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SpotifyTokens {
    pub access_token: String,
    #[serde(default)]
    pub token_type: String,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub refresh_token: String,
    pub expires_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackCandidate {
    pub name: String,
    pub uri: String,
    pub artists: Vec<String>,
    pub album: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlbumCandidate {
    pub name: String,
    pub uri: String,
    pub artists: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtistCandidate {
    pub name: String,
    pub uri: String,
    pub popularity: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaylistCandidate {
    pub name: String,
    pub uri: String,
    pub owner: Option<String>,
}

#[derive(Debug, Clone, Error)]
pub enum CatalogError {
    #[error("Spotify Web API is not authorized; run tools/spotify_auth.py")]
    NotAuthorized,
    #[error("Spotify Web API request failed: {0}")]
    Http(String),
    #[error("no matching Spotify result")]
    NoResults,
    #[error("Spotify response could not be parsed: {0}")]
    Parse(String),
    #[error("token storage error: {0}")]
    Storage(String),
}

#[derive(Debug)]
pub struct SpotifyCatalog {
    client: Client,
    client_id: String,
    market: String,
    tokens_path: PathBuf,
    tokens: Mutex<Option<SpotifyTokens>>,
}

impl SpotifyCatalog {
    pub fn new(config: &SpotifyConfig) -> Self {
        let tokens_path = expand_home(&config.tokens_file);
        let tokens = std::fs::read_to_string(&tokens_path)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok());
        Self {
            client: Client::builder()
                .user_agent(USER_AGENT)
                .build()
                .unwrap_or_else(|_| Client::new()),
            client_id: config.client_id.clone(),
            market: if config.market.is_empty() {
                "US".to_owned()
            } else {
                config.market.clone()
            },
            tokens_path,
            tokens: Mutex::new(tokens),
        }
    }

    pub fn is_authorized(&self) -> bool {
        // This is a cheap startup hint; requests still refresh/validate.
        std::fs::read_to_string(&self.tokens_path).is_ok()
    }

    async fn access_token(&self) -> Result<String, CatalogError> {
        let mut guard = self.tokens.lock().await;
        let now = unix_now();
        if let Some(tokens) = guard.as_ref() {
            if tokens.expires_at > now + 60 {
                return Ok(tokens.access_token.clone());
            }
        }

        let refresh_token = guard
            .as_ref()
            .map(|tokens| tokens.refresh_token.clone())
            .unwrap_or_default();
        if refresh_token.is_empty() {
            return Err(CatalogError::NotAuthorized);
        }
        if self.client_id.is_empty() {
            return Err(CatalogError::NotAuthorized);
        }

        let response = self
            .client
            .post(TOKEN_URL)
            .form(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", refresh_token.as_str()),
                ("client_id", self.client_id.as_str()),
            ])
            .send()
            .await
            .map_err(|err| CatalogError::Http(err.to_string()))?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            if status == StatusCode::BAD_REQUEST || status == StatusCode::UNAUTHORIZED {
                return Err(CatalogError::NotAuthorized);
            }
            return Err(CatalogError::Http(format!("{status}: {body}")));
        }

        #[derive(Deserialize)]
        struct RefreshResponse {
            access_token: String,
            #[serde(default)]
            token_type: String,
            #[serde(default)]
            scope: String,
            #[serde(default)]
            refresh_token: Option<String>,
            expires_in: i64,
        }
        let refreshed: RefreshResponse = response
            .json()
            .await
            .map_err(|err| CatalogError::Parse(err.to_string()))?;
        let tokens = SpotifyTokens {
            access_token: refreshed.access_token.clone(),
            token_type: refreshed.token_type,
            scope: refreshed.scope,
            refresh_token: refreshed.refresh_token.unwrap_or(refresh_token),
            expires_at: unix_now() + refreshed.expires_in - 30,
        };
        self.persist_tokens(&tokens)?;
        *guard = Some(tokens.clone());
        Ok(tokens.access_token)
    }

    fn persist_tokens(&self, tokens: &SpotifyTokens) -> Result<(), CatalogError> {
        if let Some(parent) = self.tokens_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|err| CatalogError::Storage(err.to_string()))?;
        }
        let raw = serde_json::to_vec_pretty(tokens)
            .map_err(|err| CatalogError::Storage(err.to_string()))?;
        std::fs::write(&self.tokens_path, raw)
            .map_err(|err| CatalogError::Storage(err.to_string()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ =
                std::fs::set_permissions(&self.tokens_path, std::fs::Permissions::from_mode(0o600));
        }
        Ok(())
    }

    async fn request_json(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<Value>,
    ) -> Result<Value, CatalogError> {
        for attempt in 0..2 {
            let token = self.access_token().await?;
            let url = format!("{API_URL}{path}");
            let mut request = self
                .client
                .request(method.clone(), &url)
                .bearer_auth(&token)
                .header(reqwest::header::ACCEPT, "application/json");
            if !query.is_empty() {
                request = request.query(query);
            }
            if let Some(body) = &body {
                request = request.json(body);
            }
            let response = request
                .send()
                .await
                .map_err(|err| CatalogError::Http(err.to_string()))?;
            let status = response.status();
            if status == StatusCode::UNAUTHORIZED && attempt == 0 {
                // Force the normal refresh path on the next attempt.
                let mut guard = self.tokens.lock().await;
                if let Some(tokens) = guard.as_mut() {
                    tokens.expires_at = 0;
                }
                continue;
            }
            if !status.is_success() {
                let body = response.text().await.unwrap_or_default();
                return Err(CatalogError::Http(format!("{status}: {body}")));
            }
            if status == StatusCode::NO_CONTENT {
                return Ok(Value::Null);
            }
            return response
                .json()
                .await
                .map_err(|err| CatalogError::Parse(err.to_string()));
        }
        Err(CatalogError::NotAuthorized)
    }

    async fn get(&self, path: &str, query: &[(&str, String)]) -> Result<Value, CatalogError> {
        self.request_json(Method::GET, path, query, None).await
    }

    async fn play_context(&self, uri: &str) -> Result<(), CatalogError> {
        self.request_json(
            Method::PUT,
            "/me/player/play",
            &[],
            Some(serde_json::json!({"context_uri": uri})),
        )
        .await?;
        Ok(())
    }

    pub async fn search_track(&self, query: &TrackQuery) -> Result<TrackCandidate, CatalogError> {
        let text = match &query.artist {
            Some(artist) if !artist.trim().is_empty() => {
                format!("{} {}", query.title, artist)
            }
            _ => query.title.clone(),
        };
        let value = self
            .get(
                "/search",
                &[
                    ("q", text),
                    ("type", "track".to_owned()),
                    ("limit", "10".to_owned()),
                    ("market", self.market.clone()),
                ],
            )
            .await?;
        best_by_score(
            parse_tracks(&value),
            |track| track_score(query, track),
            0.55,
        )
        .ok_or(CatalogError::NoResults)
    }

    pub async fn search_album(&self, text: &str) -> Result<AlbumCandidate, CatalogError> {
        // Prefer an album the user already saved. This disambiguates cases like
        // "El regreso" when Spotify also has an exact "El Regresso" by another
        // artist.
        if let Ok(value) = self.get("/me/albums", &[("limit", "50".to_owned())]).await {
            let saved = value
                .get("items")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| parse_album(item.get("album")).ok())
                        .collect()
                })
                .unwrap_or_default();
            if let Some(album) = best_by_score(saved, |album| name_score(text, &album.name), 0.80) {
                return Ok(album);
            }
        }

        let value = self
            .get(
                "/search",
                &[
                    ("q", text.to_owned()),
                    ("type", "album".to_owned()),
                    ("limit", "10".to_owned()),
                    ("market", self.market.clone()),
                ],
            )
            .await?;
        best_by_score(
            parse_albums(&value),
            |album| name_score(text, &album.name),
            0.55,
        )
        .ok_or(CatalogError::NoResults)
    }

    pub async fn search_artist(&self, text: &str) -> Result<ArtistCandidate, CatalogError> {
        let value = self
            .get(
                "/search",
                &[
                    ("q", text.to_owned()),
                    ("type", "artist".to_owned()),
                    ("limit", "10".to_owned()),
                    ("market", self.market.clone()),
                ],
            )
            .await?;
        best_by_score(
            parse_artists(&value),
            |artist| artist_score(text, artist),
            0.55,
        )
        .ok_or(CatalogError::NoResults)
    }

    pub async fn search_playlist(
        &self,
        text: &str,
        personal: bool,
    ) -> Result<PlaylistCandidate, CatalogError> {
        let normalized = normalize(text);
        if personal {
            let value = self
                .get("/me/playlists", &[("limit", "50".to_owned())])
                .await?;
            if let Some(items) = value.get("items").and_then(Value::as_array) {
                let mut best: Option<(i32, PlaylistCandidate)> = None;
                for item in items {
                    let Some(name) = item.get("name").and_then(Value::as_str) else {
                        continue;
                    };
                    let score = playlist_score(&normalized, &normalize(name));
                    if score == 0 {
                        continue;
                    }
                    let candidate = PlaylistCandidate {
                        name: name.to_owned(),
                        uri: item
                            .get("uri")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                        owner: item
                            .pointer("/owner/display_name")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                    };
                    if best
                        .as_ref()
                        .is_none_or(|(current_score, _)| score > *current_score)
                    {
                        best = Some((score, candidate));
                    }
                }
                if let Some((_, best)) = best {
                    return Ok(best);
                }
            }
        }

        let value = self
            .get(
                "/search",
                &[
                    ("q", text.to_owned()),
                    ("type", "playlist".to_owned()),
                    ("limit", "10".to_owned()),
                    ("market", self.market.clone()),
                ],
            )
            .await?;
        best_by_score(
            parse_playlists(&value),
            |playlist| name_score(text, &playlist.name),
            0.50,
        )
        .ok_or(CatalogError::NoResults)
    }

    pub async fn play_artist_context(&self, uri: &str) -> Result<(), CatalogError> {
        self.play_context(uri).await
    }
}

fn best_by_score<T>(items: Vec<T>, score: impl Fn(&T) -> f64, threshold: f64) -> Option<T> {
    let mut best: Option<(f64, T)> = None;
    for item in items {
        let value = score(&item);
        if value < threshold {
            continue;
        }
        if best.as_ref().is_none_or(|(current, _)| value > *current) {
            best = Some((value, item));
        }
    }
    best.map(|(_, item)| item)
}

fn name_score(query: &str, name: &str) -> f64 {
    let query = normalize(query);
    let name = normalize(name);
    if query.is_empty() || name.is_empty() {
        return 0.0;
    }
    if query == name {
        1.0
    } else if name.starts_with(&query) || query.starts_with(&name) {
        0.92
    } else if name.contains(&query) || query.contains(&name) {
        0.82
    } else {
        strsim::normalized_levenshtein(&query, &name)
    }
}

fn artist_score(query: &str, artist: &ArtistCandidate) -> f64 {
    // A fuzzy name match must beat an exact match from an obscure/soundalike
    // artist. Spotify search for the ASR-mangled "Gustavo Serati" returns both
    // the real Gustavo Cerati and a low-popularity "Gustavo Serati" account.
    let popularity = (artist.popularity.min(100) as f64) / 100.0;
    0.75 * name_score(query, &artist.name) + 0.25 * popularity
}

fn track_score(query: &TrackQuery, track: &TrackCandidate) -> f64 {
    let title = name_score(&query.title, &track.name);
    match &query.artist {
        Some(artist) if !artist.trim().is_empty() => {
            let artist_score = track
                .artists
                .iter()
                .map(|candidate| name_score(artist, candidate))
                .fold(0.0_f64, f64::max);
            0.7 * title + 0.3 * artist_score
        }
        _ => title,
    }
}

fn parse_tracks(value: &Value) -> Vec<TrackCandidate> {
    value
        .pointer("/tracks/items")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| parse_track(Some(item)).ok())
                .collect()
        })
        .unwrap_or_default()
}

fn parse_albums(value: &Value) -> Vec<AlbumCandidate> {
    value
        .pointer("/albums/items")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| parse_album(Some(item)).ok())
                .collect()
        })
        .unwrap_or_default()
}

fn parse_artists(value: &Value) -> Vec<ArtistCandidate> {
    value
        .pointer("/artists/items")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| parse_artist(Some(item)).ok())
                .collect()
        })
        .unwrap_or_default()
}

fn parse_playlists(value: &Value) -> Vec<PlaylistCandidate> {
    value
        .pointer("/playlists/items")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| parse_playlist(Some(item)).ok())
                .collect()
        })
        .unwrap_or_default()
}

fn parse_track(value: Option<&Value>) -> Result<TrackCandidate, CatalogError> {
    let value = value.ok_or(CatalogError::NoResults)?;
    let name = value
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| CatalogError::Parse("track name missing".to_owned()))?;
    let uri = value
        .get("uri")
        .and_then(Value::as_str)
        .ok_or_else(|| CatalogError::Parse("track uri missing".to_owned()))?;
    let artists = value
        .get("artists")
        .and_then(Value::as_array)
        .map(|artists| {
            artists
                .iter()
                .filter_map(|artist| artist.get("name").and_then(Value::as_str))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let album = value
        .pointer("/album/name")
        .and_then(Value::as_str)
        .map(str::to_owned);
    Ok(TrackCandidate {
        name: name.to_owned(),
        uri: uri.to_owned(),
        artists,
        album,
    })
}

fn parse_album(value: Option<&Value>) -> Result<AlbumCandidate, CatalogError> {
    let value = value.ok_or(CatalogError::NoResults)?;
    let name = value
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| CatalogError::Parse("album name missing".to_owned()))?;
    let uri = value
        .get("uri")
        .and_then(Value::as_str)
        .ok_or_else(|| CatalogError::Parse("album uri missing".to_owned()))?;
    let artists = value
        .get("artists")
        .and_then(Value::as_array)
        .map(|artists| {
            artists
                .iter()
                .filter_map(|artist| artist.get("name").and_then(Value::as_str))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    Ok(AlbumCandidate {
        name: name.to_owned(),
        uri: uri.to_owned(),
        artists,
    })
}

fn parse_artist(value: Option<&Value>) -> Result<ArtistCandidate, CatalogError> {
    let value = value.ok_or(CatalogError::NoResults)?;
    let name = value
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| CatalogError::Parse("artist name missing".to_owned()))?;
    let uri = value
        .get("uri")
        .and_then(Value::as_str)
        .ok_or_else(|| CatalogError::Parse("artist uri missing".to_owned()))?;
    let popularity = value
        .get("popularity")
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;
    Ok(ArtistCandidate {
        name: name.to_owned(),
        uri: uri.to_owned(),
        popularity,
    })
}

fn parse_playlist(value: Option<&Value>) -> Result<PlaylistCandidate, CatalogError> {
    let value = value.ok_or(CatalogError::NoResults)?;
    let name = value
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| CatalogError::Parse("playlist name missing".to_owned()))?;
    let uri = value
        .get("uri")
        .and_then(Value::as_str)
        .ok_or_else(|| CatalogError::Parse("playlist uri missing".to_owned()))?;
    Ok(PlaylistCandidate {
        name: name.to_owned(),
        uri: uri.to_owned(),
        owner: value
            .pointer("/owner/display_name")
            .and_then(Value::as_str)
            .map(str::to_owned),
    })
}

fn playlist_score(query: &str, name: &str) -> i32 {
    if query == name {
        100
    } else if name.starts_with(query) {
        80
    } else if name.contains(query) {
        60
    } else if query.contains(name) {
        40
    } else {
        0
    }
}

fn normalize(value: &str) -> String {
    value
        .to_lowercase()
        .chars()
        .filter(|ch| ch.is_alphanumeric() || ch.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_names() {
        assert_eq!(normalize("  Rock🎸  "), "rock");
        assert_eq!(normalize("My Playlist!"), "my playlist");
        assert!(playlist_score("musica", "musica") > playlist_score("musica", "music"));
        assert!(playlist_score("music", "music") > playlist_score("music", "musica"));
        assert!(
            name_score("el regresso", "el regreso")
                > name_score("el regresso", "el regreso del condor")
        );
    }

    #[test]
    fn prefers_popular_artist_over_soundalike() {
        let candidates = vec![
            ArtistCandidate {
                name: "Gustavo Serati".to_owned(),
                uri: "spotify:artist:fake".to_owned(),
                popularity: 0,
            },
            ArtistCandidate {
                name: "Gustavo Cerati".to_owned(),
                uri: "spotify:artist:real".to_owned(),
                popularity: 80,
            },
        ];
        let selected = best_by_score(candidates, |artist| {
            artist_score("Gustavo Serati", artist)
        }, 0.55)
        .unwrap();
        assert_eq!(selected.name, "Gustavo Cerati");
    }

    #[test]
    fn parses_a_track() {
        let value = serde_json::json!({
            "name": "The Rumbling",
            "uri": "spotify:track:1",
            "artists": [{"name": "SiM"}],
            "album": {"name": "The Rumbling"}
        });
        let track = parse_track(Some(&value)).unwrap();
        assert_eq!(track.name, "The Rumbling");
        assert_eq!(track.artists, vec!["SiM"]);
    }
}
