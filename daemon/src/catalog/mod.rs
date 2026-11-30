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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackCandidate {
    pub name: String,
    pub uri: String,
    pub artists: Vec<String>,
    pub album: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlbumCandidate {
    pub name: String,
    pub uri: String,
    pub artists: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtistCandidate {
    pub name: String,
    pub uri: String,
    pub popularity: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaylistCandidate {
    pub name: String,
    pub uri: String,
    pub owner: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct LocalIndex {
    fetched_at: i64,
    tracks: Vec<TrackCandidate>,
    artists: Vec<ArtistCandidate>,
    albums: Vec<AlbumCandidate>,
    playlists: Vec<PlaylistCandidate>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct VocabularyCache {
    fetched_at: i64,
    tracks: Vec<TrackCandidate>,
}

#[derive(Debug, Clone, Error)]
pub enum CatalogError {
    #[error("Spotify Web API is not authorized; run tools/spotify_auth.py")]
    NotAuthorized,
    #[error("Spotify Web API request failed: {0}")]
    Http(String),
    #[error("no matching Spotify result")]
    NoResults,
    #[error("no confident match; ask the user to repeat")]
    Uncertain,
    #[error("Spotify response could not be parsed: {0}")]
    Parse(String),
    #[error("unsupported Spotify operation: {0}")]
    Unsupported(String),
    #[error("token storage error: {0}")]
    Storage(String),
}

#[derive(Debug)]
pub struct SpotifyCatalog {
    client: Client,
    rate_limited_until: std::sync::atomic::AtomicI64,
    /// GET responses, keyed by path+query, for one hour.
    get_cache: Mutex<std::collections::HashMap<String, (i64, Value)>>,
    index: Mutex<Option<LocalIndex>>,
    client_id: String,
    market: String,
    tokens_path: PathBuf,
    tokens: Mutex<Option<SpotifyTokens>>,
    /// Artists the household actually listens to. They are a spell-correcting
    /// vocabulary for phonetic ASR output.
    known_artists: Vec<String>,
    /// Tracks from the known artists, fetched lazily. Used to correct titles
    /// that Whisper heard as English ("cream man" -> "Crimen").
    vocabulary: Mutex<Option<Vec<TrackCandidate>>>,
}

impl SpotifyCatalog {
    pub fn new(config: &SpotifyConfig, known_artists: &[String]) -> Self {
        let tokens_path = expand_home(&config.tokens_file);
        let tokens = std::fs::read_to_string(&tokens_path)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok());
        Self {
            client: Client::builder()
                .user_agent(USER_AGENT)
                .build()
                .unwrap_or_else(|_| Client::new()),
            rate_limited_until: std::sync::atomic::AtomicI64::new(0),
            get_cache: Mutex::new(std::collections::HashMap::new()),
            index: Mutex::new(None),
            client_id: config.client_id.clone(),
            market: if config.market.is_empty() {
                "US".to_owned()
            } else {
                config.market.clone()
            },
            tokens_path,
            tokens: Mutex::new(tokens),
            known_artists: known_artists.to_vec(),
            vocabulary: Mutex::new(None),
        }
    }

    /// Build the local index (saved tracks/albums/playlists + known-artist
    /// tracks) once, so most requests never touch the Spotify search API.
    pub async fn preload_index(&self) {
        let _ = self.local_index().await;
    }

    async fn local_index(&self) -> LocalIndex {
        {
            let guard = self.index.lock().await;
            if let Some(index) = guard.as_ref() {
                return index.clone();
            }
        }
        let cache_path = expand_home("~/.cache/voice-music/index.json");
        if let Ok(raw) = std::fs::read_to_string(&cache_path) {
            if let Ok(cached) = serde_json::from_str::<LocalIndex>(&raw) {
                if unix_now() - cached.fetched_at < 86_400 && !cached.tracks.is_empty() {
                    let mut guard = self.index.lock().await;
                    *guard = Some(cached.clone());
                    tracing::debug!(tracks = cached.tracks.len(), "local index loaded");
                    return cached;
                }
            }
        }
        match self.build_index().await {
            Ok(index) => {
                let mut guard = self.index.lock().await;
                *guard = Some(index.clone());
                if let Some(parent) = cache_path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                if let Ok(raw) = serde_json::to_string(&index) {
                    let _ = std::fs::write(&cache_path, raw);
                }
                tracing::info!(
                    tracks = index.tracks.len(),
                    artists = index.artists.len(),
                    albums = index.albums.len(),
                    playlists = index.playlists.len(),
                    "local index built"
                );
                index
            }
            Err(err) => {
                tracing::warn!(error = %err, "local index build failed");
                LocalIndex::default()
            }
        }
    }

    async fn build_index(&self) -> Result<LocalIndex, CatalogError> {
        let mut tracks: Vec<TrackCandidate> = Vec::new();
        let mut artists: Vec<ArtistCandidate> = Vec::new();
        let mut albums: Vec<AlbumCandidate> = Vec::new();
        let mut playlists: Vec<PlaylistCandidate> = Vec::new();
        let mut seen_tracks = std::collections::HashSet::new();
        let mut seen_artists = std::collections::HashSet::new();

        // Saved tracks (paginated).
        for page in 0..10 {
            let offset = (page * 50).to_string();
            let value = self
                .get(
                    "/me/tracks",
                    &[("limit", "50".to_owned()), ("offset", offset)],
                )
                .await?;
            let items = value
                .get("items")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            if items.is_empty() {
                break;
            }
            for item in &items {
                add_track(
                    item.get("track"),
                    &mut tracks,
                    &mut artists,
                    &mut seen_tracks,
                    &mut seen_artists,
                );
            }
            if items.len() < 50 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(120)).await;
        }

        // Saved albums + their tracks.
        let value = self
            .get("/me/albums", &[("limit", "50".to_owned())])
            .await?;
        if let Some(items) = value.get("items").and_then(Value::as_array) {
            for item in items {
                if let Ok(album) = parse_album(item.get("album")) {
                    albums.push(album);
                }
            }
        }
        for album in albums.iter().take(20) {
            let id = album.uri.rsplit(':').next().unwrap_or_default();
            let value = match self
                .get(
                    &format!("/albums/{id}/tracks"),
                    &[("limit", "50".to_owned())],
                )
                .await
            {
                Ok(value) => value,
                Err(err) => {
                    tracing::debug!(album = %album.name, error = %err, "skipping album tracks");
                    continue;
                }
            };
            if let Some(items) = value.get("items").and_then(Value::as_array) {
                for item in items {
                    add_track(
                        Some(item),
                        &mut tracks,
                        &mut artists,
                        &mut seen_tracks,
                        &mut seen_artists,
                    );
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(120)).await;
        }

        // Playlists + their tracks.
        let value = self
            .get("/me/playlists", &[("limit", "50".to_owned())])
            .await?;
        if let Some(items) = value.get("items").and_then(Value::as_array) {
            for item in items {
                if let Ok(playlist) = parse_playlist(Some(item)) {
                    playlists.push(playlist);
                }
            }
        }
        for playlist in playlists.iter().take(20) {
            let id = playlist.uri.rsplit(':').next().unwrap_or_default();
            // Current Spotify endpoint is /items (shape {item: ...}); keep
            // /tracks (shape {track: ...}) as a fallback for older APIs.
            let value = match self
                .get(
                    &format!("/playlists/{id}/items"),
                    &[("limit", "100".to_owned())],
                )
                .await
            {
                Ok(value) => value,
                Err(items_err) => {
                    tracing::debug!(playlist = %playlist.name, error = %items_err, "playlist items failed; trying /tracks");
                    match self
                        .get(
                            &format!("/playlists/{id}/tracks"),
                            &[("limit", "100".to_owned())],
                        )
                        .await
                    {
                        Ok(value) => value,
                        Err(err) => {
                            tracing::debug!(playlist = %playlist.name, error = %err, "skipping playlist tracks");
                            continue;
                        }
                    }
                }
            };
            let items = value.get("items").and_then(Value::as_array);
            for item in items.into_iter().flatten() {
                let track = item.get("item").or_else(|| item.get("track"));
                add_track(
                    track,
                    &mut tracks,
                    &mut artists,
                    &mut seen_tracks,
                    &mut seen_artists,
                );
            }
            tokio::time::sleep(std::time::Duration::from_millis(120)).await;
        }

        // Known artists' tracks (cached vocabulary).
        for track in self.vocabulary().await {
            if seen_tracks.insert(track.uri.clone()) {
                tracks.push(track);
            }
        }

        Ok(LocalIndex {
            fetched_at: unix_now(),
            tracks,
            artists,
            albums,
            playlists,
        })
    }

    /// Exact/near match in the local index; no API call.
    pub async fn local_track(&self, query: &TrackQuery) -> Option<TrackCandidate> {
        let index = self.local_index().await;
        let text = query.title.as_str();
        if query.artist.is_none() {
            return best_local_title(text, &index.tracks, &self.known_artists);
        }
        best_by_score(
            index.tracks,
            |track| {
                let title = name_score(text, &track.name);
                let artist = query
                    .artist
                    .as_ref()
                    .map(|artist| {
                        track
                            .artists
                            .iter()
                            .map(|candidate| name_score(artist, candidate))
                            .fold(0.0_f64, f64::max)
                    })
                    .unwrap_or(0.0);
                0.7 * title + 0.3 * artist
            },
            0.85,
        )
    }

    fn is_known_artist_track(&self, track: &TrackCandidate) -> bool {
        is_known_track(track, &self.known_artists)
    }

    async fn vocabulary(&self) -> Vec<TrackCandidate> {
        {
            let guard = self.vocabulary.lock().await;
            if let Some(tracks) = guard.as_ref() {
                return tracks.clone();
            }
        }
        let cache_path = expand_home("~/.cache/voice-music/vocabulary.json");
        if let Ok(raw) = std::fs::read_to_string(&cache_path) {
            if let Ok(cache) = serde_json::from_str::<VocabularyCache>(&raw) {
                if unix_now() - cache.fetched_at < 86_400 && !cache.tracks.is_empty() {
                    let mut guard = self.vocabulary.lock().await;
                    *guard = Some(cache.tracks.clone());
                    tracing::debug!(tracks = cache.tracks.len(), "vocabulary loaded from cache");
                    return cache.tracks;
                }
            }
        }
        let mut tracks = Vec::new();
        let mut complete = true;
        for name in &self.known_artists {
            let query = format!("artist:\"{}\"", name.replace('"', ""));
            let value = self
                .get(
                    "/search",
                    &[
                        ("q", query),
                        ("type", "track".to_owned()),
                        ("limit", "10".to_owned()),
                        ("market", self.market.clone()),
                    ],
                )
                .await;
            let Ok(value) = value else {
                complete = false;
                break;
            };
            for track in parse_tracks(&value) {
                if track
                    .artists
                    .iter()
                    .any(|artist| name_score(name, artist) >= 0.80)
                {
                    tracks.push(track);
                }
            }
            // Space the startup vocabulary calls instead of bursting.
            tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        }
        let mut guard = self.vocabulary.lock().await;
        *guard = Some(tracks.clone());
        if let Some(parent) = cache_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if complete && !tracks.is_empty() {
            if let Ok(raw) = serde_json::to_string(&VocabularyCache {
                fetched_at: unix_now(),
                tracks: tracks.clone(),
            }) {
                let _ = std::fs::write(&cache_path, raw);
            }
        }
        tracks
    }

    /// True when the text is close enough to an artist the household listens
    /// to. Callers use this to treat "play some <X>" as an artist request
    /// before Spotify's track search can match a same-spelled title.
    pub fn known_artist(&self, text: &str) -> Option<&str> {
        self.canonical_artist(text)
    }

    /// Loose recovery for an utterance the parser already rejected. Every
    /// heard word is compared with every known artist word, so filler the ASR
    /// invents ("Leisom Sedati", "Kaleisam Sedati") does not hide the name.
    pub fn recover_artist(&self, text: &str) -> Option<&str> {
        recover_artist(text, &self.known_artists)
    }

    /// Best known-artist track for a phonetic near-miss, with its similarity
    /// score. The caller confirms rather than playing when the score is low.
    pub async fn phonetic_candidate(&self, text: &str) -> Option<(TrackCandidate, f64)> {
        let vocabulary = self.vocabulary().await;
        let mut best = best_phonetic_match(text, &vocabulary);
        // The vocabulary is a top-10 sample; a respelled search catches titles
        // outside it ("Phantasma" -> "Fantasma") and can beat a soundex
        // collision inside it ("Fantasma" vs "Fantastic Voyage").
        let respelled = phonetic_respell(text);
        if respelled != text {
            if let Ok(value) = self
                .get(
                    "/search",
                    &[
                        ("q", respelled),
                        ("type", "track".to_owned()),
                        ("limit", "10".to_owned()),
                        ("market", self.market.clone()),
                    ],
                )
                .await
            {
                let hit = parse_tracks(&value)
                    .into_iter()
                    .filter(|track| {
                        track.artists.iter().any(|artist| {
                            self.known_artists
                                .iter()
                                .any(|known| name_score(known, artist) >= 0.80)
                        })
                    })
                    .map(|track| (name_score(text, &track.name), track))
                    .filter(|(score, _)| *score >= 0.40)
                    .max_by(|a, b| a.0.total_cmp(&b.0))
                    .map(|(score, track)| (track, score));
                if let Some((track, score)) = hit {
                    if best.as_ref().is_none_or(|(_, current)| score > *current) {
                        best = Some((track, score));
                    }
                }
            }
        }
        best
    }

    /// Correct a phonetic near-miss against the household artist list.
    /// "Sperati" (ASR) is within one token edit of "Gustavo Cerati", and
    /// Spotify would otherwise return a band literally called Octavia Sperati.
    fn canonical_artist(&self, text: &str) -> Option<&str> {
        match_known_artist(text, &self.known_artists)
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
        if unix_now()
            < self
                .rate_limited_until
                .load(std::sync::atomic::Ordering::Relaxed)
        {
            return Err(CatalogError::Http(
                "429 rate limited (cooling down)".to_owned(),
            ));
        }
        let cache_key = (method == Method::GET).then(|| {
            let query_text: Vec<String> = query
                .iter()
                .map(|(key, value)| format!("{key}={value}"))
                .collect();
            format!("{path}?{}", query_text.join("&"))
        });
        if let Some(key) = cache_key.as_ref() {
            let cache = self.get_cache.lock().await;
            if let Some((stored_at, value)) = cache.get(key) {
                if unix_now() - stored_at < 3_600 {
                    return Ok(value.clone());
                }
            }
        }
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
            } else if method == Method::PUT || method == Method::POST {
                // Spotify returns 411 for body-less PUTs unless the length is
                // explicit (e.g. saving a track to Liked Songs).
                request = request.header(reqwest::header::CONTENT_LENGTH, "0");
            }
            let response = request
                .send()
                .await
                .map_err(|err| CatalogError::Http(err.to_string()))?;
            let status = response.status();
            if status == StatusCode::TOO_MANY_REQUESTS {
                // Honour Retry-After; hammering during a penalty is pointless.
                let wait = response
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.trim().parse::<i64>().ok())
                    .unwrap_or(60)
                    .clamp(60, 7200);
                self.rate_limited_until
                    .store(unix_now() + wait, std::sync::atomic::Ordering::Relaxed);
                let body = response.text().await.unwrap_or_default();
                tracing::warn!(wait_secs = wait, "Spotify quota exceeded; cooling down");
                return Err(CatalogError::Http(format!("429 rate limited: {body}")));
            }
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
            let bytes = response
                .bytes()
                .await
                .map_err(|err| CatalogError::Parse(err.to_string()))?;
            if bytes.is_empty() {
                return Ok(Value::Null);
            }
            let value: Value = serde_json::from_slice(&bytes)
                .map_err(|err| CatalogError::Parse(err.to_string()))?;
            if let Some(key) = cache_key.as_ref() {
                let mut cache = self.get_cache.lock().await;
                if cache.len() > 500 {
                    cache.clear();
                }
                cache.insert(key.clone(), (unix_now(), value.clone()));
            }
            return Ok(value);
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
        let mut query = query.clone();
        tracing::debug!(title = %query.title, artist = ?query.artist, "track search");
        if query.artist.is_none() {
            if let Some((title, artist)) =
                split_known_artist_link(&query.title, &self.known_artists)
            {
                query.title = title;
                query.artist = Some(artist);
            }
        }
        let query = &query;
        let text = match &query.artist {
            Some(artist) if !artist.trim().is_empty() => {
                format!("{} {}", query.title, artist)
            }
            _ => query.title.clone(),
        };
        if let Some(track) = self.local_track(query).await {
            tracing::debug!(title = %text, resolved = %track.name, "local track match");
            return Ok(track);
        }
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
        let picked = best_by_score(
            parse_tracks(&value),
            |track| {
                let mut score = track_score(query, track);
                if query.artist.is_none() && self.is_known_artist_track(track) {
                    // Prefer a version by one of the household's artists when
                    // the title alone is ambiguous.
                    score += 0.12;
                }
                score
            },
            track_threshold(query),
        );
        tracing::debug!(
            title = %query.title,
            artist = ?query.artist,
            picked = ?picked.as_ref().map(|track| (&track.name, &track.artists)),
            "track search scored"
        );
        picked.ok_or(CatalogError::NoResults)
    }

    pub async fn search_album(&self, text: &str) -> Result<AlbumCandidate, CatalogError> {
        // Prefer a saved album from the local index.
        let index = self.local_index().await;
        if let Some(album) =
            best_by_score(index.albums, |album| name_score(text, &album.name), 0.80)
        {
            return Ok(album);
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
        let query = self.canonical_artist(text).unwrap_or(text);
        if query != text {
            tracing::debug!(heard = %text, resolved = %query, "artist corrected");
        }
        let index = self.local_index().await;
        if let Some(artist) = best_by_score(
            index.artists,
            |artist| artist_name_score(query, &artist.name),
            0.85,
        ) {
            tracing::debug!(artist = %artist.name, "local artist match");
            return Ok(artist);
        }
        let value = self
            .get(
                "/search",
                &[
                    ("q", query.to_owned()),
                    ("type", "artist".to_owned()),
                    ("limit", "10".to_owned()),
                    ("market", self.market.clone()),
                ],
            )
            .await?;
        choose_artist(query, parse_artists(&value))
    }

    pub async fn search_playlist(
        &self,
        text: &str,
        personal: bool,
    ) -> Result<PlaylistCandidate, CatalogError> {
        let normalized = normalize(text);
        if personal {
            let index = self.local_index().await;
            let mut best: Option<(i32, PlaylistCandidate)> = None;
            for playlist in index.playlists {
                let score = playlist_score(&normalized, &normalize(&playlist.name));
                if score == 0 {
                    continue;
                }
                if best.as_ref().is_none_or(|(current, _)| score > *current) {
                    best = Some((score, playlist));
                }
            }
            if let Some((_, playlist)) = best {
                return Ok(playlist);
            }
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

    /// Save or remove the current track in the user's Liked Songs.
    ///
    /// February 2026 Development Mode apps use the generic library endpoint;
    /// the old `/me/tracks?ids=...` route returns 403.
    pub async fn set_track_saved(&self, uri: &str, saved: bool) -> Result<(), CatalogError> {
        if !uri.starts_with("spotify:track:") || uri.len() <= "spotify:track:".len() {
            return Err(CatalogError::Unsupported(
                "only Spotify tracks can be liked".to_owned(),
            ));
        }
        let method = if saved { Method::PUT } else { Method::DELETE };
        self.request_json(method, "/me/library", &[("uris", uri.to_owned())], None)
            .await?;
        Ok(())
    }

    /// Start the user's Liked Songs context through the active Connect device.
    pub async fn play_liked_songs(&self) -> Result<(), CatalogError> {
        self.request_json(
            Method::PUT,
            "/me/player/play",
            &[],
            Some(serde_json::json!({"context_uri": "spotify:collection:tracks"})),
        )
        .await?;
        Ok(())
    }
}

/// A track title may be matched more loosely when the request also names an
/// artist. Without one, an ASR slip like "soda" (for "Soda Stereo") must not
/// resolve to an unrelated track named "sOLA"; require an exact, prefix or
/// substring title match and let the caller fall back to an artist search.
fn track_threshold(query: &TrackQuery) -> f64 {
    let artistless = query
        .artist
        .as_deref()
        .is_none_or(|artist| artist.trim().is_empty());
    if artistless { 0.80 } else { 0.55 }
}

/// Pick an artist from an already relevance-ranked Spotify result list.
///
/// Spotify's ranking resolves phonetic spellings better than our string
/// metric ("Serati" -> Gustavo Cerati), so trust its first result when the
/// name match is strong. Otherwise require a clear margin over the runner-up
/// and refuse (rather than guess) when the candidates are close.
/// A structural match is an exact name, or a word-boundary prefix/substring.
/// Pure spelling similarity is not enough: "sedati" is one edit from the artist
/// "Sedat", but that is not what the listener said.
fn structural_match(query: &str, name: &str) -> bool {
    let query = normalize(query);
    let name = normalize(name);
    !query.is_empty()
        && !name.is_empty()
        && (query == name
            || word_prefix(&name, &query)
            || word_prefix(&query, &name)
            || word_contains(&name, &query)
            || word_contains(&query, &name))
}

fn acceptable_artist(query: &str, artist: &ArtistCandidate) -> bool {
    structural_match(query, &artist.name) || artist_name_score(query, &artist.name) >= 0.90
}

/// Pick an artist from Spotify's relevance-ordered results.
///
/// Only structural matches pass. A phonetic miss must be corrected first by
/// `match_known_artist`, which uses the household vocabulary; otherwise the
/// user is asked to repeat instead of hearing a soundalike.
fn choose_artist(
    query: &str,
    items: Vec<ArtistCandidate>,
) -> Result<ArtistCandidate, CatalogError> {
    if items.is_empty() {
        return Err(CatalogError::NoResults);
    }
    // Keep Spotify's relevance order; it resolves ties between equal names.
    if let Some((index, _)) = items
        .iter()
        .enumerate()
        .find(|(_, artist)| acceptable_artist(query, artist))
    {
        return Ok(items.into_iter().nth(index).expect("index in range"));
    }

    let best = items
        .iter()
        .map(|artist| artist_name_score(query, &artist.name))
        .fold(0.0_f64, f64::max);
    if best >= 0.45 {
        return Err(CatalogError::Uncertain);
    }
    Err(CatalogError::NoResults)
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

/// Prefix match on a word boundary. A bare fragment must not match the first
/// half of a longer word: "sedati" is not a prefix of "sedative".
fn word_prefix(long: &str, short: &str) -> bool {
    long.starts_with(short) && long[short.len()..].starts_with(' ')
}

/// Substring match that starts and ends on word boundaries.
fn word_contains(long: &str, short: &str) -> bool {
    long.match_indices(short).any(|(start, _)| {
        let before = start == 0 || long[..start].ends_with(' ');
        let end = start + short.len();
        let after = end == long.len() || long[end..].starts_with(' ');
        before && after
    })
}

fn name_score(query: &str, name: &str) -> f64 {
    let query = normalize(query);
    let name = normalize(name);
    if query.is_empty() || name.is_empty() {
        return 0.0;
    }
    if query == name {
        1.0
    } else if word_prefix(&name, &query) || word_prefix(&query, &name) {
        0.92
    } else if word_contains(&name, &query) || word_contains(&query, &name) {
        0.82
    } else {
        // Compare without spaces too: ASR often splits compounds and Spotify
        // appends remaster suffixes ("sobre dosis de tv" vs "sobredosis de
        // t.v. - remasterizado 2007").
        let query_compact: String = query.chars().filter(|ch| !ch.is_whitespace()).collect();
        let name_compact: String = name.chars().filter(|ch| !ch.is_whitespace()).collect();
        // Only compare compact forms for whole multi-word names or long
        // single words: "red" must not match inside "sobredosis".
        if query.split_whitespace().count() >= 2
            && query_compact.len() >= 6
            && (name.split_whitespace().count() >= 2 || name_compact.len() >= 6)
        {
            if name_compact == query_compact {
                return 1.0;
            }
            if name_compact.starts_with(&query_compact) || query_compact.starts_with(&name_compact)
            {
                return 0.92;
            }
            if name_compact.contains(&query_compact) || query_compact.contains(&name_compact) {
                return 0.82;
            }
        }
        strsim::normalized_levenshtein(&query, &name)
    }
}

/// Similarity of a spoken query to an artist name, including a match against
/// any single word of a multi-word name. "Cerati" is pronounced "Serati" in
/// Spanish, and the surname token still matches the real artist even when the
/// whole-name distance is large because of the given name.
/// Articles and short connectives must not identify an artist: "la excepción"
/// is not "La Mosca" just because both start with "la".
fn is_weak_token(word: &str) -> bool {
    word.len() < 3
        || matches!(
            word,
            "the" | "los" | "las" | "del" | "and" | "de" | "el" | "la" | "y" | "of"
        )
}

fn artist_name_score(query: &str, name: &str) -> f64 {
    let whole = name_score(query, name);
    let token = normalize(name)
        .split_whitespace()
        .filter(|word| !is_weak_token(word))
        .map(|word| name_score(query, word))
        .fold(0.0_f64, f64::max);
    whole.max(token)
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
    let popularity = value.get("popularity").and_then(Value::as_u64).unwrap_or(0) as u32;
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

/// Best household artist for a phonetic ASR spelling, if it is close enough.
fn match_known_artist<'a>(text: &str, known: &'a [String]) -> Option<&'a str> {
    if normalize(text).len() < 4 {
        return None;
    }
    known
        .iter()
        .map(|name| (artist_name_score(text, name), name))
        .filter(|(score, _)| *score >= 0.70)
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, name)| name.as_str())
}

/// Loose match used only after the parser has failed. It compares words, so
/// an invented filler word ahead of the artist does not break the match.
fn recover_artist<'a>(text: &str, known: &'a [String]) -> Option<&'a str> {
    let heard: Vec<String> = normalize(text)
        .split_whitespace()
        .filter(|word| !is_weak_token(word))
        .map(str::to_owned)
        .collect();
    if heard.is_empty() {
        return None;
    }
    known
        .iter()
        .map(|name| {
            let score = normalize(name)
                .split_whitespace()
                .filter(|word| !is_weak_token(word))
                .flat_map(|word| heard.iter().map(move |token| name_score(token, word)))
                .fold(0.0_f64, f64::max);
            (score, name)
        })
        .filter(|(score, _)| *score >= 0.65)
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, name)| name.as_str())
}

/// Fold Spanish accents so "adios" and "Adiós" compare equal.
fn fold_char(ch: char) -> char {
    match ch {
        'á' | 'à' | 'ä' | 'â' | 'ã' => 'a',
        'é' | 'è' | 'ë' | 'ê' => 'e',
        'í' | 'ì' | 'ï' | 'î' => 'i',
        'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
        'ú' | 'ù' | 'ü' | 'û' => 'u',
        'ñ' => 'n',
        'ç' => 'c',
        other => other,
    }
}

fn normalize(value: &str) -> String {
    value
        .to_lowercase()
        .chars()
        .map(fold_char)
        .filter(|ch| ch.is_alphanumeric() || ch.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Coarse phonetic key (Soundex over the concatenated words). "cream man" and
/// "crimen" both collapse to C655.
fn soundex(value: &str) -> String {
    fn code(ch: char) -> u8 {
        match ch {
            'b' | 'f' | 'p' | 'v' => 1,
            'c' | 'g' | 'j' | 'k' | 'q' | 's' | 'x' | 'z' => 2,
            'd' | 't' => 3,
            'l' => 4,
            'm' | 'n' => 5,
            'r' => 6,
            _ => 0,
        }
    }

    // "ph" is pronounced /f/ ("phantasma" ~ "fantasma").
    let normalized = normalize(value)
        .replace("ph", "f")
        .replace("ck", "k")
        .replace("qu", "k");
    let letters: Vec<char> = normalized
        .chars()
        .filter(|ch| ch.is_ascii_alphabetic())
        .collect();
    let Some(&first) = letters.first() else {
        return String::new();
    };
    let mut key = String::new();
    key.push(first.to_ascii_uppercase());
    let mut previous = code(first);
    for ch in letters.into_iter().skip(1) {
        let digit = code(ch);
        if digit != 0 && digit != previous {
            key.push((b'0' + digit) as char);
        }
        previous = digit;
    }
    key.truncate(4);
    key
}

/// Find a known-artist track whose title sounds like what Whisper heard.
/// Split a Spanish "title de artist" only when the suffix is a household
/// artist, so titles like "Sobredosis de TV" stay whole.
fn split_known_artist_link(text: &str, known: &[String]) -> Option<(String, String)> {
    let lower = text.to_ascii_lowercase();
    let (index, _) = lower.match_indices(" de ").last()?;
    let title = text[..index].trim();
    let suffix = text[index + 4..].trim();
    if title.is_empty() || suffix.is_empty() {
        return None;
    }
    known
        .iter()
        .find(|name| name_score(suffix, name) >= 0.80)
        .map(|name| (title.to_owned(), name.clone()))
}

/// Add a track and its artists to the index, deduplicated.
fn add_track(
    track: Option<&Value>,
    tracks: &mut Vec<TrackCandidate>,
    artists: &mut Vec<ArtistCandidate>,
    seen_tracks: &mut std::collections::HashSet<String>,
    seen_artists: &mut std::collections::HashSet<String>,
) {
    let Some(track) = track else {
        return;
    };
    if let Ok(parsed) = parse_track(Some(track)) {
        if seen_tracks.insert(parsed.uri.clone()) {
            tracks.push(parsed);
        }
    }
    if let Some(items) = track.get("artists").and_then(Value::as_array) {
        for item in items {
            if let Ok(artist) = parse_artist(Some(item)) {
                if seen_artists.insert(artist.uri.clone()) {
                    artists.push(artist);
                }
            }
        }
    }
}

/// Exact/near title from the cached known-artist vocabulary, no API call.
fn best_local_title(
    query: &str,
    vocabulary: &[TrackCandidate],
    known_artists: &[String],
) -> Option<TrackCandidate> {
    vocabulary
        .iter()
        .map(|track| {
            let mut score =
                name_score(query, &track.name).max(title_prefix_score(query, &track.name));
            if is_known_track(track, known_artists) {
                score += 0.08;
            }
            (score, track)
        })
        .filter(|(score, _)| *score >= 0.93)
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, track)| track.clone())
}

fn is_known_track(track: &TrackCandidate, known_artists: &[String]) -> bool {
    track.artists.iter().any(|artist| {
        known_artists
            .iter()
            .any(|known| name_score(artist, known) >= 0.90)
    })
}

/// Match the leading words of a spoken title even when ASR appends junk or
/// Spotify appends a remaster suffix:
/// "disco eterno, va, hizo el estereo" vs "Disco Eterno - Remasterizado 2007".
fn title_prefix_score(query: &str, name: &str) -> f64 {
    let query = normalize(query);
    let name = normalize(name);
    let q_all: Vec<&str> = query.split_whitespace().collect();
    // Whisper often prepends "y"/"and" before the actual title.
    let start = q_all
        .iter()
        .position(|word| !matches!(*word, "y" | "and" | "the" | "a" | "an"))
        .unwrap_or(0);
    let q = &q_all[start..];
    let n: Vec<&str> = name.split_whitespace().collect();
    let limit = q.len().min(n.len()).min(4);
    let mut matched = 0;
    while matched < limit && q[matched] == n[matched] {
        matched += 1;
    }
    if matched >= 2 {
        0.90 + 0.02 * matched as f64
    } else {
        0.0
    }
}

fn best_phonetic_match(
    query: &str,
    vocabulary: &[TrackCandidate],
) -> Option<(TrackCandidate, f64)> {
    let key = soundex(query);
    if key.len() < 3 {
        return None;
    }
    vocabulary
        .iter()
        .filter(|track| soundex(&track.name) == key)
        .map(|track| (name_score(query, &track.name), track))
        .filter(|(score, _)| *score >= 0.40)
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(score, track)| (track.clone(), score))
}

/// Respellings Whisper produces for Spanish/English words with the same sound.
fn phonetic_respell(text: &str) -> String {
    text.to_ascii_lowercase()
        .replace("ph", "f")
        .replace("ck", "k")
        .replace("qu", "k")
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

    fn known(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn matches_track_title_prefix_before_artist_noise() {
        let tracks = vec![
            TrackCandidate {
                name: "Disco Eterno - Remasterizado 2007".to_owned(),
                uri: "spotify:track:disco".to_owned(),
                artists: vec!["Soda Stereo".to_owned()],
                album: None,
            },
            TrackCandidate {
                name: "Paseando por Roma - Remasterizado 2007".to_owned(),
                uri: "spotify:track:paseando".to_owned(),
                artists: vec!["Soda Stereo".to_owned()],
                album: None,
            },
        ];
        let known_artists = known(&["Soda Stereo"]);
        let hit = best_local_title("disco eterno, va, hizo el estereo", &tracks, &known_artists)
            .expect("prefix match");
        assert_eq!(hit.uri, "spotify:track:disco");

        let tracks = vec![
            TrackCandidate {
                name: "Trátame Suavemente - Remasterizado 2007".to_owned(),
                uri: "spotify:track:soda".to_owned(),
                artists: vec!["Soda Stereo".to_owned()],
                album: None,
            },
            TrackCandidate {
                name: "Trátame Suavemente".to_owned(),
                uri: "spotify:track:other".to_owned(),
                artists: vec!["Macha Y El Bloque Depresivo".to_owned()],
                album: None,
            },
        ];
        let hit = best_local_title("y tratame suavemente", &tracks, &known_artists)
            .expect("weak prefix match");
        assert_eq!(hit.uri, "spotify:track:soda");
    }

    #[test]
    fn folds_accents_and_phonetic_keys() {
        assert_eq!(normalize("Adiós"), "adios");
        assert_eq!(soundex("Crimen"), "C655");
        assert_eq!(soundex("cream man"), "C655");
        assert_eq!(soundex("Phantasma"), soundex("Fantasma"));
        assert_eq!(phonetic_respell("Phantasma"), "fantasma");
        assert_eq!(phonetic_respell("Crimen"), "crimen");
        assert_eq!(soundex("3 men").len(), 2);
        assert_eq!(soundex("La Excepción"), soundex("la excepcion"));
    }

    #[test]
    fn keeps_de_titles_whole_unless_the_suffix_is_an_artist() {
        let known = known(&["Gustavo Cerati", "Soda Stereo"]);
        assert_eq!(
            split_known_artist_link("crimen de cerati", &known),
            Some(("crimen".to_owned(), "Gustavo Cerati".to_owned()))
        );
        assert_eq!(split_known_artist_link("sobre dosis de tv", &known), None);
        assert!(
            name_score(
                "sobre dosis de tv",
                "Sobredosis de T.V. - Remasterizado 2007"
            ) >= 0.80
        );
    }

    #[test]
    fn phonetic_match_fixes_misheard_titles() {
        let vocabulary = vec![TrackCandidate {
            name: "Crimen".to_owned(),
            uri: "spotify:track:crimen".to_owned(),
            artists: vec!["Gustavo Cerati".to_owned()],
            album: None,
        }];
        assert_eq!(
            best_phonetic_match("cream man", &vocabulary)
                .map(|(track, _)| track.uri)
                .as_deref(),
            Some("spotify:track:crimen")
        );
        assert!(best_phonetic_match("3 men", &vocabulary).is_none());
        assert!(best_phonetic_match("completely different", &vocabulary).is_none());
    }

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
    fn matches_an_artist_by_phonetic_surname() {
        assert!(artist_name_score("Serati", "Gustavo Cerati") >= 0.60);
        assert!(artist_name_score("Soda", "Soda Stereo") >= 0.60);
        assert!(artist_name_score("Serati", "Lana Del Rey") < 0.60);
    }

    #[test]
    fn rejects_one_edit_soundalikes() {
        let items = vec![
            ArtistCandidate {
                name: "Sedat".to_owned(),
                uri: "spotify:artist:sedat".to_owned(),
                popularity: 0,
            },
            ArtistCandidate {
                name: "Gustavo Cerati".to_owned(),
                uri: "spotify:artist:cerati".to_owned(),
                popularity: 0,
            },
        ];
        assert!(matches!(
            choose_artist("sedati", items),
            Err(CatalogError::Uncertain)
        ));
    }

    #[test]
    fn accepts_a_surname_against_the_full_name() {
        let items = vec![ArtistCandidate {
            name: "Gustavo Cerati".to_owned(),
            uri: "spotify:artist:cerati".to_owned(),
            popularity: 0,
        }];
        assert_eq!(
            choose_artist("cerati", items).unwrap().uri,
            "spotify:artist:cerati"
        );
    }

    #[test]
    fn keeps_spotify_rank_among_equal_names() {
        let items = vec![
            ArtistCandidate {
                name: "Soda Stereo".to_owned(),
                uri: "spotify:artist:soda".to_owned(),
                popularity: 0,
            },
            ArtistCandidate {
                name: "Soda Infinito".to_owned(),
                uri: "spotify:artist:sodainfinito".to_owned(),
                popularity: 0,
            },
        ];
        assert_eq!(
            choose_artist("soda", items).unwrap().uri,
            "spotify:artist:soda"
        );
    }

    #[test]
    fn short_fragments_do_not_match_longer_words() {
        // "sedati" was resolving to the track "Sedative - Slowed" by prefix.
        assert!(name_score("sedati", "Sedative - Slowed") < 0.80);
        assert!(name_score("rumbling", "The Rumbling") >= 0.80);
        assert!(name_score("soda", "Soda Stereo") >= 0.80);
    }

    #[test]
    fn corrects_phonetic_miss_against_known_artists() {
        let known = known(&[
            "Andrés Calamaro",
            "Soda Stereo",
            "Gustavo Cerati",
            "Eminem",
            "L.V.",
        ]);
        assert_eq!(
            match_known_artist("Sperati", &known),
            Some("Gustavo Cerati")
        );
        assert_eq!(match_known_artist("Serati", &known), Some("Gustavo Cerati"));
        assert_eq!(match_known_artist("cerati", &known), Some("Gustavo Cerati"));
        assert_eq!(match_known_artist("radiohead", &known), None);
    }

    #[test]
    fn articles_do_not_identify_an_artist() {
        let known = known(&[
            "La Mosca",
            "Gustavo Cerati",
            "Soda Stereo",
            "Eminem",
            "La Vela Puerca",
        ]);
        assert_eq!(match_known_artist("La Excepcion", &known), None);
        assert_eq!(match_known_artist("La Mosca", &known), Some("La Mosca"));
        assert_eq!(match_known_artist("Cerati", &known), Some("Gustavo Cerati"));
        assert_eq!(recover_artist("La Excepcion", &known), None);
    }

    #[test]
    fn recovers_an_artist_from_a_rejected_utterance() {
        let known = known(&[
            "Andrés Calamaro",
            "Soda Stereo",
            "Gustavo Cerati",
            "Eminem",
            "L.V.",
        ]);
        assert_eq!(
            recover_artist("Leisom Sedati", &known),
            Some("Gustavo Cerati")
        );
        assert_eq!(
            recover_artist("Kaleisam Sedati", &known),
            Some("Gustavo Cerati")
        );
        assert_eq!(recover_artist("Thank you", &known), None);
    }

    #[test]
    fn refuses_close_candidates_instead_of_guessing() {
        let items = vec![
            ArtistCandidate {
                name: "Gustavo Cerati".to_owned(),
                uri: "spotify:artist:cerati".to_owned(),
                popularity: 0,
            },
            ArtistCandidate {
                name: "Sedafis".to_owned(),
                uri: "spotify:artist:sedafis".to_owned(),
                popularity: 0,
            },
        ];
        assert!(matches!(
            choose_artist("sedati", items),
            Err(CatalogError::Uncertain)
        ));
    }

    #[test]
    fn refuses_weak_matches() {
        let items = vec![
            ArtistCandidate {
                name: "The Strokes".to_owned(),
                uri: "spotify:artist:strokes".to_owned(),
                popularity: 0,
            },
            ArtistCandidate {
                name: "The Killers".to_owned(),
                uri: "spotify:artist:killers".to_owned(),
                popularity: 0,
            },
        ];
        assert!(matches!(
            choose_artist("Z.D.", items),
            Err(CatalogError::NoResults)
        ));
    }

    #[test]
    fn falls_back_to_scoring_when_first_result_is_unrelated() {
        let items = vec![
            ArtistCandidate {
                name: "Lana Del Rey".to_owned(),
                uri: "spotify:artist:lana".to_owned(),
                popularity: 0,
            },
            ArtistCandidate {
                name: "Gustavo Cerati".to_owned(),
                uri: "spotify:artist:cerati".to_owned(),
                popularity: 80,
            },
        ];
        let selected = choose_artist("cerati", items).unwrap();
        assert_eq!(selected.uri, "spotify:artist:cerati");
    }

    #[test]
    fn artistless_track_queries_need_a_strong_title_match() {
        // "soda" (for "Soda Stereo") must not become "sOLA" by Montano.
        let artistless = TrackQuery {
            title: "soda".to_owned(),
            artist: None,
            album: None,
        };
        assert!(name_score("soda", "sOLA") < track_threshold(&artistless));
        assert!(
            name_score("somewhere i belong", "Somewhere I Belong") >= track_threshold(&artistless)
        );

        // Naming the artist allows the looser fuzzy threshold.
        let with_artist = TrackQuery {
            title: "without mane".to_owned(),
            artist: Some("Eminem".to_owned()),
            album: None,
        };
        assert_eq!(track_threshold(&with_artist), 0.55);
        assert!(name_score("without mane", "Without Me") >= track_threshold(&with_artist));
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
